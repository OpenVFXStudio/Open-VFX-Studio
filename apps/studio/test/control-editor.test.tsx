// The control editor (plan 2d, Task 5; Decision 11): a tool over the preview with its own bar — kind, strength, Show
// map / Show reference, Make again with its settings, Done; Escape leaves. A pose's joints are dots to drag (kept on
// the picture), to remove (right-click, or Delete on the chosen one) and to place again; people are added and removed.
// Done sends the new joints (POST /api/controls/pose); Make again sends new settings (POST /api/controls/remake).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ControlEditor } from '../src/preview/ControlEditor'
import { Preview } from '../src/preview/Preview'
import { openControlEditor } from '../src/controls'
import { useStudio, type Job } from '../src/store'
import { buildFixture } from './fixtures'

// jsdom has no PointerEvent: a mouse event carrying a pointer id stands in for it.
class FakePointerEvent extends MouseEvent {
  pointerId: number
  constructor(type: string, init: MouseEventInit & { pointerId?: number } = {}) {
    super(type, init)
    this.pointerId = init.pointerId ?? 1
  }
}
;(globalThis as any).PointerEvent ??= FakePointerEvent

const P = (x: number, y: number): [number, number] => [x, y]
// OpenPose-18: nose, neck, r_shoulder, r_elbow, r_wrist, l_shoulder, l_elbow, l_wrist, r_hip, r_knee, r_ankle, l_hip,
// l_knee, l_ankle, r_eye, l_eye, r_ear, l_ear.
const body = () => [
  P(0.5, 0.2), P(0.5, 0.3), P(0.4, 0.3), P(0.35, 0.45), P(0.3, 0.6), P(0.6, 0.3), P(0.65, 0.45), null,
  P(0.45, 0.6), P(0.45, 0.75), P(0.45, 0.9), P(0.55, 0.6), P(0.55, 0.75), P(0.55, 0.9), P(0.48, 0.18), P(0.52, 0.18), null, null,
]
const lone = () => Array.from({ length: 18 }, (_, i) => (i === 0 ? P(0.8, 0.2) : null))
const POSE = () => ({ width: 1000, height: 500, people: [{ body: body() }, { body: lone() }] })

let calls: { method: string; url: string; body: any }[] = []
let info: Record<string, unknown> = {}
let busy = false
const posts = (url: string) => calls.filter((c) => c.method === 'POST' && c.url === url).map((c) => c.body)
const HUMAN = { kind: 'human', name: 'user' }

function setup(kind = 'pose', settings: Record<string, unknown> = {}) {
  const fx = buildFixture()
  const a = fx.project.assets.a!
  const ref = { ...a, id: 'ref1', kind: 'image', path: 'media/dancer.png', width: 1000, height: 500, durationFrames: 0 }
  const map = { ...ref, id: 'map1', path: 'generated/cj1/control.png', role: 'control', of: 'ref1', meta: { control: { kind, settings, label: { use: 'commercial', credit: false } } } }
  info = { asset: 'map1', path: map.path, of: 'ref1', kind, detector: kind === 'pose' ? 'vitpose' : null, settings, label: { use: 'commercial', credit: false }, licence: 'Apache-2.0', from: { asset: 'ref1' }, ...(kind === 'pose' ? { pose: POSE() } : {}) }
  useStudio.setState({
    project: { ...fx.project, assets: { ...fx.project.assets, ref1: ref, map1: map } } as never,
    sequences: fx.sequences,
    currentSequence: fx.seqId,
    lang: 'en',
    jobs: [],
    toast: null,
    guides: { sdxl: [{ key: 'g1', kind: kind as never, source: 'asset', asset: 'ref1', map: 'map1', strength: 0.8, start: 0, end: 1 }] },
    controlEdit: null,
  })
}

beforeEach(() => {
  calls = []
  busy = false
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const method = init?.method ?? 'GET'
    calls.push({ method, url: u, body: init?.body ? JSON.parse(init.body) : undefined })
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/session') return ok({ mediaToken: 'mt' })
    if (u === '/api/controls/map1') return ok(info)
    if (busy && (u === '/api/controls/pose' || u === '/api/controls/remake'))
      return new Response(JSON.stringify({ error: { code: 'Busy', message: 'map1 is being changed', item: 'map1' } }), { status: 409 })
    if (u === '/api/controls/pose') return ok({ id: 'pj1', kind: 'control-pose', label: 'Pose', state: 'queued', progress: 0, log: [] })
    if (u === '/api/controls/remake') return ok({ id: 'rj1', kind: 'control-remake', label: 'Remake', state: 'queued', progress: 0, log: [] })
    return ok({})
  })
  setup()
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ controlEdit: null })
})

/** Opens the editor from a button (focus returns there), as the guide's Edit does. */
async function openEditor() {
  render(
    <>
      <button type="button" onClick={() => useStudio.setState({ controlEdit: { asset: 'map1', model: 'sdxl', key: 'g1' } })}>
        Edit
      </button>
      <ControlEditor />
    </>,
  )
  const edit = screen.getByRole('button', { name: 'Edit' })
  edit.focus()
  fireEvent.click(edit)
  const el = await screen.findByTestId('control-editor')
  await waitFor(() => expect(calls.some((c) => c.url === '/api/controls/map1')).toBe(true))
  return el
}
/** The picture: 1000 × 500 px on screen, at the origin. */
async function picture() {
  const pic = await screen.findByTestId('control-picture')
  pic.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 500, right: 1000, bottom: 500, x: 0, y: 0, toJSON: () => ({}) })
  return pic
}
const bar = () => within(screen.getByTestId('control-editor').querySelector('.control-bar') as HTMLElement)
/** A job the editor started ends. */
function endJob(id: string, state: 'done' | 'failed', error: string | null = null) {
  act(() => {
    useStudio.setState((s) => ({ jobs: s.jobs.map((j): Job => (j.id === id ? { ...j, state, error, progress: 1 } : j)) }))
  })
}
const joint = (name: string, person = 1) => screen.getByRole('button', { name: `${name} (person ${person})` })
const done = async () => {
  fireEvent.click(bar().getByRole('button', { name: 'Done' }))
  await waitFor(() => expect(posts('/api/controls/pose')).toHaveLength(1))
  return posts('/api/controls/pose')[0]
}

describe('The control editor inside the preview', () => {
  beforeEach(() => {
    HTMLMediaElement.prototype.pause = () => undefined
    HTMLMediaElement.prototype.play = async () => undefined
  })

  it("keys in the editor stay there: arrows nudge the chosen joint, not the playhead; J/K/L and Space don't play", async () => {
    useStudio.setState({ playhead: 30, controlEdit: { asset: 'map1', model: 'sdxl', key: 'g1' } })
    render(<Preview />)
    await screen.findByTestId('control-editor')
    await waitFor(() => expect(joint('Nose')).toBeTruthy())
    fireEvent.click(joint('Nose'))
    const play = screen.getByTestId('btn-play')
    const label = play.getAttribute('aria-label')
    for (const key of ['ArrowRight', 'ArrowRight', 'ArrowDown', 'l', 'j', 'k', ' ']) fireEvent.keyDown(joint('Nose'), { key })
    expect(useStudio.getState().playhead).toBe(30)
    expect(play.getAttribute('aria-label')).toBe(label)
    fireEvent.click(bar().getByRole('button', { name: 'Done' }))
    await waitFor(() => expect(posts('/api/controls/pose')).toHaveLength(1))
    expect(posts('/api/controls/pose')[0].pose.people[0].body[0]).toEqual([0.52, 0.21])
  })

  // Live check L4: the review tools (Select, Box, Pen, Comment) covered the editor's corner. They go while it is open.
  it('hides the preview review tools while the editor is open, and brings them back when it closes', async () => {
    render(<Preview />)
    expect(screen.getByRole('toolbar', { name: 'Comment tools' })).toBeTruthy()
    act(() => useStudio.setState({ controlEdit: { asset: 'map1', model: 'sdxl', key: 'g1' } }))
    await screen.findByTestId('control-editor')
    expect(screen.queryByRole('toolbar', { name: 'Comment tools' })).toBeNull()
    act(() => {
      fireEvent.keyDown(window, { key: 'Escape' })
    })
    expect(screen.getByRole('toolbar', { name: 'Comment tools' })).toBeTruthy()
  })
})

// Live check L4: on the editor's dark glass bar the chosen pill read as the unchosen one (light mode's white pill fill
// under light text). What floats over the picture keeps the dark glass's own fills, whatever the theme, and the chosen
// pill is the amber one (DESIGN.md §2: the one chosen item in a set).
describe('the editor bar in both themes', () => {
  it('dark glass sets its own fills and line, and a chosen pill has an amber rim', async () => {
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8')
    const block = css.match(/\/\* What floats over the picture: dark glass[^]*?\n\}/)![0]
    for (const v of ['--lg-fill:', '--lg-fill-hi:', '--glass-line:', '--tally-wash:', '--tally-line:', '--ink:', '--range-track:']) expect(block).toContain(v)
    expect(css).toMatch(/\.gen-pill\.on[^{]*\{[^}]*box-shadow:\s*inset 0 0 0 1px var\(--tally-line\)/)
    // The chosen pill's rule comes after the glass pill rule it must win over.
    expect(css.lastIndexOf('.gen-pill.on')).toBeGreaterThan(css.lastIndexOf('.gen-pill {'))
  })

  it('the chosen view pill is marked chosen', async () => {
    await openEditor()
    const map = await waitFor(() => bar().getByRole('radio', { name: 'Show map' }))
    const ref = bar().getByRole('radio', { name: 'Show reference' })
    const on = () => [map, ref].map((r) => r.closest('label')!.classList.contains('on'))
    const checked = () => [map, ref].map((r) => (r as HTMLInputElement).checked)
    expect(on()).toEqual(checked())
    fireEvent.click(checked()[0] ? ref : map)
    expect(on()).toEqual(checked())
  })

  // The coordinator's call (2026-12-10): the people list was a tall, mostly empty box that pushed the picture left. It
  // is a narrow column sized to its content, at the top, and the picture centres in the rest.
  it('the people list is a compact column sized to its content', async () => {
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8')
    const side = [...css.matchAll(/\n\.control-side\s*\{([^}]*)\}/g)].map((x) => x[1]).join(';')
    expect(side).toMatch(/align-self:\s*flex-start/)
    expect(side).toMatch(/width:\s*max-content/)
    expect(side).toMatch(/max-width:\s*\d+px/)
    expect(side).not.toMatch(/width:\s*clamp/)
    expect(css).toMatch(/\.control-side-actions\s*\{[^}]*flex-direction:\s*column/)
    expect(css).toMatch(/\.control-missing\s*\{[^}]*flex-direction:\s*column/)
    // The list still sits beside the picture (never over it).
    await openEditor()
    await waitFor(() => expect(screen.getByRole('complementary', { name: 'People' })).toBeTruthy())
    const main = document.querySelector('.control-main')!
    expect([...main.children].map((c) => c.className)).toEqual(['control-stage', 'control-side scroll-area'])
  })
})

describe('The control editor over the preview', () => {
  it('opens with its own bar: kind, strength, Show map / Show reference, Done; Escape leaves and focus goes back', async () => {
    await openEditor()
    expect(bar().getByText('Pose')).toBeTruthy()
    expect((bar().getByRole('slider', { name: 'Strength' }) as HTMLInputElement).value).toBe('0.8')
    expect(bar().getByRole('radio', { name: 'Show map' })).toBeTruthy()
    expect(bar().getByRole('radio', { name: 'Show reference' })).toBeTruthy()
    expect(bar().getByRole('button', { name: 'Done' })).toBeTruthy()
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(screen.queryByTestId('control-editor')).toBeNull()
    expect(useStudio.getState().controlEdit).toBeNull()
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Edit' }))
    expect(posts('/api/controls/pose')).toHaveLength(0)
  })

  it('strength in the bar is the guide strength', async () => {
    await openEditor()
    fireEvent.change(bar().getByRole('slider', { name: 'Strength' }), { target: { value: '1.2' } })
    expect(useStudio.getState().guides.sdxl![0]!.strength).toBe(1.2)
  })

  it('Show map and Show reference switch the picture', async () => {
    await openEditor()
    const img = () => (screen.getByTestId('control-picture').querySelector('img') as HTMLImageElement).src
    await waitFor(() => expect(img()).toContain('/media/asset/ref1'))
    fireEvent.click(bar().getByRole('radio', { name: 'Show map' }))
    expect(img()).toContain('/media/asset/map1')
  })

  it('dragging a joint past the edge keeps it on the picture; Done sends the joints (Review Focus 5)', async () => {
    await openEditor()
    const pic = await picture()
    const wrist = joint('Right wrist')
    fireEvent.pointerDown(wrist, { clientX: 300, clientY: 300, button: 0, pointerId: 1 })
    fireEvent.pointerMove(pic, { clientX: 1250, clientY: -40, pointerId: 1 })
    fireEvent.pointerUp(pic, { clientX: 1250, clientY: -40, pointerId: 1 })
    const sent = await done()
    expect(sent.asset).toBe('map1')
    expect(sent.actor).toEqual(HUMAN)
    expect(sent.pose.width).toBe(1000)
    expect(sent.pose.people[0].body[4]).toEqual([1, 0])
    expect(sent.pose.people[0].body[3]).toEqual([0.35, 0.45])
    // The editor waits for the new picture, then leaves.
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'pj1')).toBe(true))
    expect(screen.getByTestId('control-editor')).toBeTruthy()
    endJob('pj1', 'done')
    await waitFor(() => expect(screen.queryByTestId('control-editor')).toBeNull())
  })

  it('Done is shut while its change is on the way: a double click sends once', async () => {
    await openEditor()
    fireEvent.contextMenu(joint('Nose', 2))
    const btn = bar().getByRole('button', { name: 'Done' }) as HTMLButtonElement
    fireEvent.click(btn)
    fireEvent.click(btn)
    await waitFor(() => expect(posts('/api/controls/pose')).toHaveLength(1))
    expect(btn.disabled).toBe(true)
    await new Promise((r) => setTimeout(r, 20))
    expect(posts('/api/controls/pose')).toHaveLength(1)
  })

  it('a pose redraw that fails says why in the editor, which stays open', async () => {
    await openEditor()
    fireEvent.contextMenu(joint('Nose', 2))
    fireEvent.click(bar().getByRole('button', { name: 'Done' }))
    await waitFor(() => expect(useStudio.getState().jobs.some((j) => j.id === 'pj1')).toBe(true))
    endJob('pj1', 'failed', 'the engine stopped')
    expect(await screen.findByText(/the engine stopped/)).toBeTruthy()
    expect(screen.getByTestId('control-editor')).toBeTruthy()
    expect((bar().getByRole('button', { name: 'Done' }) as HTMLButtonElement).disabled).toBe(false)
  })

  it('a click that only chooses a joint does not move it', async () => {
    await openEditor()
    const pic = await picture()
    fireEvent.pointerDown(joint('Nose'), { clientX: 503, clientY: 102, button: 0, pointerId: 1 })
    fireEvent.pointerUp(pic, { clientX: 503, clientY: 102, pointerId: 1 })
    fireEvent.click(joint('Nose'))
    fireEvent.click(bar().getByRole('button', { name: 'Done' }))
    expect(screen.queryByTestId('control-editor')).toBeNull()
    expect(posts('/api/controls/pose')).toHaveLength(0)
  })

  it('opening the editor ends a subject pick the proper way', async () => {
    useStudio.setState({ vfxPick: { item: 'clipA', session: 's1', mask: null, atSec: 1 } })
    openControlEditor({ asset: 'map1', model: 'sdxl', key: 'g1' })
    expect(useStudio.getState().vfxPick).toBeNull()
    await waitFor(() => expect(posts('/api/vfx/pick/stop')).toEqual([{ session: 's1' }]))
  })

  it('placing a joint when nobody is left makes a person of that joint alone', async () => {
    await openEditor()
    const pic = await picture()
    const side = within(screen.getByRole('complementary'))
    fireEvent.contextMenu(joint('Nose', 2))
    fireEvent.click(side.getByRole('button', { name: 'Remove person' }))
    fireEvent.click(side.getByRole('button', { name: 'Place Nose' }))
    fireEvent.click(pic, { clientX: 100, clientY: 50 })
    const sent = await done()
    expect(sent.pose.people).toHaveLength(1)
    expect(sent.pose.people[0].body[0]).toEqual([0.1, 0.1])
    expect(sent.pose.people[0].body.filter(Boolean)).toHaveLength(1)
  })

  it('Tab stays inside the editor', async () => {
    await openEditor()
    const ed = screen.getByTestId('control-editor')
    const inside = () => ed.contains(document.activeElement)
    const doneBtn = bar().getByRole('button', { name: 'Done' })
    doneBtn.focus()
    fireEvent.keyDown(doneBtn, { key: 'Tab' })
    expect(inside()).toBe(true)
    expect(document.activeElement).not.toBe(doneBtn)
    const first = document.activeElement as HTMLElement
    fireEvent.keyDown(first, { key: 'Tab', shiftKey: true })
    expect(document.activeElement).toBe(doneBtn)
  })

  it('a drag inside the picture lands where the pointer is', async () => {
    await openEditor()
    const pic = await picture()
    fireEvent.pointerDown(joint('Nose'), { clientX: 500, clientY: 100, button: 0, pointerId: 1 })
    fireEvent.pointerMove(pic, { clientX: 250, clientY: 125, pointerId: 1 })
    fireEvent.pointerUp(pic, { clientX: 250, clientY: 125, pointerId: 1 })
    expect((await done()).pose.people[0].body[0]).toEqual([0.25, 0.25])
  })

  it('right-click removes a joint; Delete removes the chosen one', async () => {
    await openEditor()
    fireEvent.contextMenu(joint('Left knee'))
    expect(screen.queryByRole('button', { name: 'Left knee (person 1)' })).toBeNull()
    fireEvent.click(joint('Left ankle'))
    // Handled by the editor on the chosen joint, wherever focus is inside it.
    fireEvent.keyDown(screen.getByTestId('control-editor'), { key: 'Delete' })
    const sent = await done()
    expect(sent.pose.people[0].body[12]).toBeNull()
    expect(sent.pose.people[0].body[13]).toBeNull()
  })

  it('a person with no joints left is removed', async () => {
    await openEditor()
    fireEvent.contextMenu(joint('Nose', 2))
    const sent = await done()
    expect(sent.pose.people).toHaveLength(1)
  })

  it('+ Person adds a figure; Remove person takes the chosen one away', async () => {
    await openEditor()
    const side = within(screen.getByRole('complementary'))
    fireEvent.click(side.getByRole('button', { name: '+ Person' }))
    expect(joint('Neck', 3)).toBeTruthy()
    fireEvent.click(side.getByRole('radio', { name: 'Person 1' }))
    fireEvent.click(side.getByRole('button', { name: 'Remove person' }))
    const sent = await done()
    expect(sent.pose.people).toHaveLength(2)
    expect(sent.pose.people[0].body.filter(Boolean)).toHaveLength(1)
    expect(sent.pose.people[1].body.every((p: unknown) => Array.isArray(p))).toBe(true)
  })

  it('places a missing joint: choose it in the list, then click the picture', async () => {
    await openEditor()
    const pic = await picture()
    const side = within(screen.getByRole('complementary'))
    fireEvent.click(side.getByRole('button', { name: 'Place Left wrist' }))
    expect(bar().getByText(/Click the picture to place the left wrist/i)).toBeTruthy()
    fireEvent.click(pic, { clientX: 700, clientY: 300 })
    expect(joint('Left wrist')).toBeTruthy()
    expect((await done()).pose.people[0].body[7]).toEqual([0.7, 0.6])
  })

  it('a map already being changed (409 Busy): the editor stays open and says so', async () => {
    busy = true
    await openEditor()
    fireEvent.contextMenu(joint('Nose', 2))
    fireEvent.click(bar().getByRole('button', { name: 'Done' }))
    await waitFor(() => expect(useStudio.getState().toast).toBe('This map is being changed. Try again when that is done.'))
    expect(screen.getByTestId('control-editor')).toBeTruthy()
  })

  it('Done with nothing changed sends nothing', async () => {
    await openEditor()
    fireEvent.click(bar().getByRole('button', { name: 'Done' }))
    expect(screen.queryByTestId('control-editor')).toBeNull()
    expect(posts('/api/controls/pose')).toHaveLength(0)
  })

  it('edges: Make again sends the new thresholds', async () => {
    cleanup()
    setup('edges', { low: 100, high: 200 })
    await openEditor()
    expect(screen.queryByRole('complementary')).toBeNull()
    const low = await waitFor(() => bar().getByRole('spinbutton', { name: 'Low threshold' }) as HTMLInputElement)
    expect(low.value).toBe('100')
    fireEvent.change(low, { target: { value: '50' } })
    fireEvent.change(bar().getByRole('spinbutton', { name: 'High threshold' }), { target: { value: '150' } })
    fireEvent.click(bar().getByRole('button', { name: 'Make again' }))
    await waitFor(() => expect(posts('/api/controls/remake')).toEqual([{ asset: 'map1', settings: { low: 50, high: 150 }, actor: HUMAN }]))
    expect(useStudio.getState().jobs.some((j) => j.id === 'rj1')).toBe(true)
    endJob('rj1', 'failed', 'thresholds out of range')
    expect(await screen.findByText(/thresholds out of range/)).toBeTruthy()
  })

  it('soft edges: Make again sends the line strength; depth has nothing to change, so no Make again', async () => {
    cleanup()
    setup('softedge', { strength: 0.5 })
    await openEditor()
    const s = await waitFor(() => bar().getByRole('spinbutton', { name: 'Line strength' }))
    fireEvent.change(s, { target: { value: '0.8' } })
    fireEvent.click(bar().getByRole('button', { name: 'Make again' }))
    await waitFor(() => expect(posts('/api/controls/remake')[0]).toEqual({ asset: 'map1', settings: { strength: 0.8 }, actor: HUMAN }))
    cleanup()
    calls = []
    // 2d UX audit 14: the same model on the same picture makes the same depth map; a button that changes nothing goes.
    setup('depth')
    await openEditor()
    await waitFor(() => expect(bar().getByText('Depth')).toBeTruthy())
    expect(bar().queryByRole('button', { name: 'Make again' })).toBeNull()
  })

  it('reads in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    await openEditor()
    expect(bar().getByText('포즈')).toBeTruthy()
    expect(bar().getByRole('radio', { name: '맵 보기' })).toBeTruthy()
    expect(bar().getByRole('button', { name: '완료' })).toBeTruthy()
    expect(screen.getByRole('button', { name: '오른쪽 손목(사람 1)' })).toBeTruthy()
    act(() => {
      fireEvent.keyDown(window, { key: 'Escape' })
    })
  })
})

// 2d UX (brief item 1): the editor shows one still picture, so while it is open the playhead stays put. Opening it
// pauses; Play, the frame steps, J/K/L, Space and any other playhead move (a timeline click, an edit request's row) do
// nothing and say why next to the transport; Done, Cancel or Escape give playback back.
describe('playback is locked while the editor is open', () => {
  beforeEach(() => {
    HTMLMediaElement.prototype.pause = () => undefined
    HTMLMediaElement.prototype.play = async () => undefined
  })

  it('pauses, refuses every way of moving the playhead with a hint, and unlocks on Cancel', async () => {
    // A refusal from an earlier opening (the live check) is not shown again when the editor opens.
    useStudio.setState({ playhead: 30, playLockHint: Date.now() - 5000 })
    render(<Preview />)
    const play = screen.getByTestId('btn-play')
    fireEvent.click(play)
    expect(play.getAttribute('aria-label')).toBe('Pause')
    act(() => useStudio.setState({ controlEdit: { asset: 'map1', model: 'sdxl', key: 'g1' } }))
    await screen.findByTestId('control-editor')
    await waitFor(() => expect(play.getAttribute('aria-label')).toBe('Play'))
    const at = useStudio.getState().playhead
    expect(screen.queryByText('Close the editor to play')).toBeNull()

    fireEvent.click(play)
    expect(play.getAttribute('aria-label')).toBe('Play')
    expect(screen.getByRole('status').textContent).toBe('Close the editor to play')
    fireEvent.click(screen.getByRole('button', { name: 'Next frame' }))
    fireEvent.click(screen.getByRole('button', { name: 'Previous frame' }))
    for (const key of ['l', 'j', 'ArrowRight', 'ArrowLeft']) fireEvent.keyDown(screen.getByTestId('preview'), { key })
    fireEvent.keyDown(document.body, { key: ' ' })
    // A click on the timeline's ruler, or on an edit request: both move the playhead through the store.
    act(() => useStudio.getState().setPlayhead(90))
    expect(useStudio.getState().playhead).toBe(at)
    expect(play.getAttribute('aria-label')).toBe('Play')

    fireEvent.click(bar().getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(screen.queryByTestId('control-editor')).toBeNull())
    fireEvent.click(screen.getByRole('button', { name: 'Next frame' }))
    expect(useStudio.getState().playhead).toBe(at + 1)
    act(() => useStudio.getState().setPlayhead(90))
    expect(useStudio.getState().playhead).toBe(90)
    fireEvent.click(play)
    expect(play.getAttribute('aria-label')).toBe('Pause')
    fireEvent.click(play)
  })

  it('says it in Korean', async () => {
    useStudio.setState({ lang: 'ko', controlEdit: { asset: 'map1', model: 'sdxl', key: 'g1' } })
    render(<Preview />)
    await screen.findByTestId('control-editor')
    fireEvent.click(screen.getByTestId('btn-play'))
    expect(screen.getByRole('status').textContent).toBe('재생하려면 편집기를 닫아 주세요')
  })
})

describe('the editor knows its map', () => {
  // Brief item 2: where the picture came from, so the person knows what they are editing.
  it('the bar says where the picture came from: a file, or a clip’s file and its source time', async () => {
    await openEditor()
    expect(await bar().findByText('From: dancer.png')).toBeTruthy()
    cleanup()
    // A frame grabbed from clip A (media/a.mp4) at 3.2 s of its source.
    setup()
    useStudio.setState((s) => ({
      project: {
        ...s.project!,
        assets: { ...s.project!.assets, ref1: { ...s.project!.assets.ref1!, path: 'generated/rj1/reference.png', role: 'reference', of: 'a', meta: { reference: { item: 'clipA', atSec: 1.2, sourceSec: 3.2 } } } },
      } as never,
    }))
    await openEditor()
    expect(await bar().findByText('From: a.mp4 · 0:03.20')).toBeTruthy()
  })

  // Audit 5: an undo or the agent changes the open map. Without edits of its own the editor reads it again; with
  // edits it says so and offers the new map (Done would otherwise draw stale joints over it).
  it('reads the map again when it changes from outside, and asks first when it has edits of its own', async () => {
    await openEditor()
    await waitFor(() => expect(joint('Neck')).toBeTruthy())
    const reads = () => calls.filter((c) => c.method === 'GET' && c.url === '/api/controls/map1').length
    const moveMap = (path: string, pose: unknown) => {
      info = { ...info, path, pose }
      act(() => {
        useStudio.setState((s) => ({ project: { ...s.project!, assets: { ...s.project!.assets, map1: { ...s.project!.assets.map1!, path } } } as never }))
      })
    }
    moveMap('generated/aj1/control.png', { width: 1000, height: 500, people: [{ body: lone() }] })
    await waitFor(() => expect(reads()).toBe(2))
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Neck (person 1)' })).toBeNull())
    expect(screen.queryByText(/This map was changed meanwhile/)).toBeNull()

    // Now an edit of its own (nudge the nose), then the map changes again.
    fireEvent.click(joint('Nose'))
    fireEvent.keyDown(joint('Nose'), { key: 'ArrowRight' })
    moveMap('generated/aj2/control.png', POSE())
    expect(await bar().findByText('This map was changed meanwhile (an undo or the agent).')).toBeTruthy()
    expect(reads()).toBe(2)
    fireEvent.click(bar().getByRole('button', { name: 'Load the new map' }))
    await waitFor(() => expect(reads()).toBe(3))
    await waitFor(() => expect(joint('Neck')).toBeTruthy())
    expect(bar().queryByText(/This map was changed meanwhile/)).toBeNull()
  })

  it('a map that is gone (its making undone) closes the editor', async () => {
    await openEditor()
    act(() => {
      useStudio.setState((s) => {
        const { map1: _, ...rest } = s.project!.assets
        return { project: { ...s.project!, assets: rest } as never }
      })
    })
    await waitFor(() => expect(screen.queryByTestId('control-editor')).toBeNull())
  })

  // Audit 11: the guide the editor's strength belongs to is removed.
  it('removing its guide closes the editor', async () => {
    await openEditor()
    await waitFor(() => expect(bar().getByRole('slider', { name: 'Strength' })).toBeTruthy())
    act(() => useStudio.setState({ guides: { sdxl: [] } }))
    await waitFor(() => expect(screen.queryByTestId('control-editor')).toBeNull())
  })

  // Brief item 4: Escape in a dialog over the editor (Settings, the model library, the agent window) closes only it.
  it('Escape in another dialog leaves the editor open', async () => {
    const { rerender } = render(
      <>
        <ControlEditor />
        <div role="dialog" aria-modal="true" aria-label="Settings">
          <input aria-label="Search settings" />
        </div>
      </>,
    )
    act(() => useStudio.setState({ controlEdit: { asset: 'map1', model: 'sdxl', key: 'g1' } }))
    await screen.findByTestId('control-editor')
    fireEvent.keyDown(screen.getByRole('textbox', { name: 'Search settings' }), { key: 'Escape' })
    fireEvent.keyDown(document.body, { key: 'Escape' })
    expect(screen.getByTestId('control-editor')).toBeTruthy()
    rerender(<ControlEditor />)
    fireEvent.keyDown(document.body, { key: 'Escape' })
    await waitFor(() => expect(screen.queryByTestId('control-editor')).toBeNull())
  })
})

// The coordinator's call (2026-12-10): leaving with pose edits not yet sent asks first; with none it leaves at once.
// The editor says it holds unsent edits (`controlEdit.dirty`), so Generate can wait for Done or Cancel.
describe('leaving with unsent pose edits', () => {
  const ask = () => useStudio.getState().confirm
  const answer = (yes: boolean) =>
    act(() => {
      const c = useStudio.getState().confirm!
      useStudio.setState({ confirm: null })
      c.resolve(yes)
    })

  it('Cancel and Escape ask "Discard your pose changes?"; Keep editing stays, Discard leaves without sending', async () => {
    await openEditor()
    await waitFor(() => expect(joint('Nose')).toBeTruthy())
    expect(useStudio.getState().controlEdit?.dirty).toBeFalsy()
    fireEvent.click(joint('Nose'))
    fireEvent.keyDown(joint('Nose'), { key: 'ArrowRight' })
    await waitFor(() => expect(useStudio.getState().controlEdit?.dirty).toBe(true))

    fireEvent.click(bar().getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(ask()).not.toBeNull())
    expect(ask()).toMatchObject({ text: 'Discard your pose changes?', ok: 'Discard', cancel: 'Keep editing' })
    answer(false)
    await new Promise((r) => setTimeout(r, 0))
    expect(screen.getByTestId('control-editor')).toBeTruthy()

    fireEvent.keyDown(joint('Nose'), { key: 'Escape' })
    await waitFor(() => expect(ask()).not.toBeNull())
    answer(false)
    await new Promise((r) => setTimeout(r, 0))
    fireEvent.keyDown(window, { key: 'Escape' })
    await waitFor(() => expect(ask()).not.toBeNull())
    answer(true)
    await waitFor(() => expect(screen.queryByTestId('control-editor')).toBeNull())
    expect(posts('/api/controls/pose')).toHaveLength(0)
  })

  it('without edits Cancel leaves at once', async () => {
    await openEditor()
    await waitFor(() => expect(joint('Nose')).toBeTruthy())
    fireEvent.click(bar().getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(screen.queryByTestId('control-editor')).toBeNull())
    expect(ask()).toBeNull()
  })

  it('asks in Korean', async () => {
    useStudio.setState({ lang: 'ko' })
    await openEditor()
    await waitFor(() => expect(screen.getByRole('button', { name: '코(사람 1)' })).toBeTruthy())
    const nose = screen.getByRole('button', { name: '코(사람 1)' })
    fireEvent.click(nose)
    fireEvent.keyDown(nose, { key: 'ArrowRight' })
    fireEvent.click(bar().getByRole('button', { name: '취소' }))
    await waitFor(() => expect(ask()).not.toBeNull())
    expect(ask()).toMatchObject({ text: '포즈에서 바꾼 것을 버릴까요?', ok: '버리기', cancel: '계속 편집' })
    answer(true)
  })
})

describe('review fixes (2d UX)', () => {
  it('a source time rounds to hundredths before the minutes: never 0:60.00', async () => {
    const { sourceTime } = await import('../src/controls')
    expect(sourceTime(59.999)).toBe('1:00.00')
    expect(sourceTime(3.2)).toBe('0:03.20')
    expect(sourceTime(125.456)).toBe('2:05.46')
  })

  it('Edit on another guide asks before unsent pose edits are dropped', async () => {
    useStudio.setState({ controlEdit: { asset: 'map1', model: 'sdxl', key: 'g1', dirty: true }, confirm: null })
    const opening = openControlEditor({ asset: 'map2', model: 'flux', key: 'g2' })
    await waitFor(() => expect(useStudio.getState().confirm?.text).toBe('Discard your pose changes?'))
    act(() => {
      const c = useStudio.getState().confirm!
      useStudio.setState({ confirm: null })
      c.resolve(false)
    })
    await opening
    expect(useStudio.getState().controlEdit).toMatchObject({ asset: 'map1', dirty: true })
    const again = openControlEditor({ asset: 'map2', model: 'flux', key: 'g2' })
    await waitFor(() => expect(useStudio.getState().confirm).not.toBeNull())
    act(() => {
      const c = useStudio.getState().confirm!
      useStudio.setState({ confirm: null })
      c.resolve(true)
    })
    await again
    expect(useStudio.getState().controlEdit).toEqual({ asset: 'map2', model: 'flux', key: 'g2' })
    // Without unsent edits it opens at once.
    useStudio.setState({ controlEdit: { asset: 'map1', model: 'sdxl', key: 'g1' } })
    await openControlEditor({ asset: 'map2', model: 'flux', key: 'g2' })
    expect(useStudio.getState().confirm).toBeNull()
    expect(useStudio.getState().controlEdit?.asset).toBe('map2')
  })

  it('the lock hint rule sits with the transport, before the volume', async () => {
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    let dir = process.cwd()
    while (!existsSync(join(dir, 'apps/studio/src/styles.css')) && dirname(dir) !== dir) dir = dirname(dir)
    const css = readFileSync(join(dir, 'apps/studio/src/styles.css'), 'utf8')
    const hint = css.indexOf('.transport-hint {')
    const volumeComment = css.indexOf("/* The preview's volume, at the right end of the transport")
    expect(hint).toBeGreaterThan(-1)
    expect(hint).toBeLessThan(volumeComment)
  })
})
