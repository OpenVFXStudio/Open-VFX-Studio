// Transitions and fades on the timeline as the user has them: the pointer, the keys, the menus, a drop from the library,
// and the inspector. Every edit goes through /api/ops and is checked as the core checks it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { createProject, itemEnd, type ClipItem, type Op, type Sequence, type Track } from '@ovs/project'
import { Timeline } from '../src/timeline/Timeline'
import { CutInspector, FadeRows } from '../src/panels/CutInspector'
import { TransitionsPanel } from '../src/panels/TransitionsPanel'
import { CUT_DRAG_TYPE } from '../src/panels/cutDrag'
import { changeCutOps, jointsMeant, jointsOf, putCutOps, setDefaultCut } from '../src/timeline/cuts'
import { DARK_PALETTE, draw } from '../src/timeline/draw'
import { resetEffectCatalog } from '../src/effectCatalog'
import { useStudio } from '../src/store'
import { refused } from './publicOps'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, start: number, len = 100, o: Partial<ClipItem> = {}): ClipItem => ({ id, type: 'clip', start, version: 1, asset: 'a', in: 100, out: 100 + len, volumeDb: 0, transform: T, ...o })
const track = (id: string, kind: Track['kind'], items: ClipItem[], o: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items, ...o })
const cut = (to: string, length = 40, o: object = {}) => ({ transition: { to, kind: 'dissolve', length, ...o } })
/** The effect pages there are: a transition of this project, a kept one, and an effect that is none. */
const OWN = [{ name: 'progress', kind: 'number', min: 0, max: 1, default: 0.5 }, { name: 'side', kind: 'choice', options: ['from', 'to'], default: 'to' }]
const INK = { use: 'effects/ink.html', path: 'effects/ink.html', title: 'Ink', about: 'Spreads like ink', settings: [...OWN, { name: 'size', kind: 'number', min: 0, max: 2, default: 1, label: 'Drop size' }, { name: 'hard', kind: 'toggle', default: false }], ko: { title: '잉크', labels: { size: '방울 크기' } } }
const CARDS = { kept: [{ use: 'kept:iris', id: 'iris', title: 'Iris', settings: OWN }], project: [INK, { use: 'effects/glow.html', path: 'effects/glow.html', title: 'Glow', settings: [] }] }
const posts: { ops: Op[]; description?: string }[] = []
let rev = 0

async function open(tracks: Track[], extra: Partial<ReturnType<typeof useStudio.getState>> = {}) {
  rev = 0
  const p = createProject('T')
  const seq = { ...p.sequence, id: 's', tracks }
  const a = { id: 'a', path: 'a.mp4', kind: 'video' as const, durationFrames: 900, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} }
  const project = { ...p.project, fps: 30, assets: { a }, sequenceIds: ['s'], mainSequence: 's' }
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (u === '/api/effects/use') return ok({ path: 'effects/iris.html' })
    if (u === '/api/effects') return ok({ builtin: [], ...CARDS })
    if (init?.method === 'POST') {
      const body = JSON.parse(init.body ?? '{}')
      if (u !== '/api/ops') return ok({})
      posts.push(body)
      const why = refused(body.ops)
      if (why) return new Response(JSON.stringify({ error: { code: 'Invalid', message: why } }), { status: 400 })
      useStudio.getState().handleEvent({ type: 'ops', actor: body.actor, ops: body.ops, touched: {}, clientBatchId: body.clientBatchId, rev: ++rev } as never)
      return ok({ rev, touched: {}, undone: 1, conflicts: [] })
    }
    if (u === '/api/project') return ok({ dir: '/p', project, rev: 0 })
    if (u.startsWith('/api/sequence/')) return ok({ ...seq, rev: 0 })
    return ok({ jobs: [], comments: [], agents: [], entries: [], runs: [] })
  })
  await useStudio.getState().load()
  useStudio.setState({ lang: 'en', selection: [], cuts: [], playhead: 0, tool: 'select', snapping: true, linking: true, closeGaps: false, clipboard: null, toast: null, range: null, ...extra })
}
const now = (): Sequence => useStudio.getState().sequences.get('s')!
const item = (id: string) => now().tracks.flatMap((t) => t.items).find((i) => i.id === id) as ClipItem
const base = () => [track('V1', 'video', [clip('p', 0, 100, { link: 'l' }), clip('q', 100, 100, { link: 'k' }), clip('r', 300)]), track('A1', 'audio', [clip('s', 0, 100, { link: 'l' }), clip('t', 100, 100, { link: 'k' })])]
const pair = (o: object = cut('q')) => [track('V1', 'video', [clip('p', 0, 100, o), clip('q', 100), clip('r', 200)])]

// Medium rows: V1 is 60 px under the 26 px ruler, its names' strip the first 17. One frame a pixel.
const Y = { name: 26 + 8, body: 26 + 40, handle: 26 + 19 }
const canvas = () => screen.getByTestId('timeline-canvas')
const key = (k: string, o: object = {}) => fireEvent.keyDown(screen.getByTestId('timeline'), { key: k, ...o })
const down = (x: number, y: number, o: object = {}) => fireEvent.pointerDown(canvas(), { clientX: x, clientY: y, pointerId: 1, button: 0, ...o })
const move = (x: number, y: number) => fireEvent.pointerMove(canvas(), { clientX: x, clientY: y, pointerId: 1 })
const up = (x: number, y: number) => fireEvent.pointerUp(canvas(), { clientX: x, clientY: y, pointerId: 1 })
const click = (x: number, y: number, o: object = {}) => (down(x, y, o), up(x, y))
const drag = (x0: number, x1: number, y: number) => (down(x0, y), move((x0 + x1) / 2, y), move(x1, y), up(x1, y))
async function show(tracks: Track[], extra: Parameters<typeof open>[1] = {}) {
  await open(tracks, extra)
  render(<Timeline />)
}

beforeEach(() => {
  resetEffectCatalog()
  posts.length = 0
  localStorage.clear()
  localStorage.setItem('ovs.timeline.rowSize', 'm')
  if (!('PointerEvent' in globalThis)) (globalThis as any).PointerEvent = class extends MouseEvent {
    pointerId: number
    constructor(type: string, o: any) {
      super(type, o)
      this.pointerId = o?.pointerId ?? 1
    }
  }
  HTMLCanvasElement.prototype.getContext = (() => null) as never
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('the shortcut', () => {
  it('puts the default transition on the cut nearest the playhead, and on the sound cut of its partners', async () => {
    await show(base(), { playhead: 90 })
    key('t', { ctrlKey: true })
    expect(item('p').transition).toEqual({ to: 'q', kind: 'dissolve', length: 30 })
    expect(item('s').transition).toEqual({ to: 't', kind: 'dissolve', length: 30 })
    expect(posts).toHaveLength(1)
    expect(posts[0]!.description).toBe('Transition')
    expect(useStudio.getState().cuts).toEqual(['p'])
  })
  it('goes to every cut between chosen clips', async () => {
    await show(pair({}), { selection: ['p', 'q', 'r'] })
    key('t', { ctrlKey: true })
    expect([item('p').transition?.to, item('q').transition?.to]).toEqual(['q', 'r'])
  })
  it('says so when no two clips touch', async () => {
    await show([track('V1', 'video', [clip('p', 0), clip('q', 150)])])
    key('t', { ctrlKey: true })
    expect(posts).toEqual([])
    expect(useStudio.getState().toast).toContain('No cut here')
  })
  it('says when a picture has to stand still', async () => {
    await show([track('V1', 'video', [clip('p', 0, 100, { in: 800, out: 900 }), clip('q', 100)])])
    key('t', { ctrlKey: true })
    expect(useStudio.getState().toast).toContain('stands still')
  })
})

describe('the transition under the pointer', () => {
  it('is chosen by a click, lets the clips go, and Delete takes only it', async () => {
    await show(pair(), { selection: ['r'] })
    click(105, Y.body)
    expect(useStudio.getState()).toMatchObject({ cuts: ['p'], selection: [] })
    key('Delete')
    expect(now().tracks[0]!.items).toHaveLength(3)
    expect(item('p').transition).toBeUndefined()
    expect(posts[0]!.description).toBe('Remove transition')
  })
  it('leaves the clips their edges in the strip with their names', async () => {
    await show(pair())
    drag(98, 88, Y.name)
    expect(itemEnd(item('p'))).toBe(90)
    expect(useStudio.getState().cuts).toEqual([])
  })
  it('gets longer by its ends: both when it stands on the cut, one when it is after it', async () => {
    await show(pair())
    drag(119, 129, Y.body)
    expect(item('p').transition).toEqual({ to: 'q', kind: 'dissolve', length: 60 })
    cleanup()
    await show(pair(cut('q', 40, { align: 'start' })))
    drag(139, 129, Y.body)
    expect(item('p').transition).toEqual({ to: 'q', kind: 'dissolve', length: 30, align: 'start' })
  })
  it('moves to before or after the cut by its body', async () => {
    await show(pair())
    drag(100, 122, Y.body)
    expect(item('p').transition?.align).toBe('start')
    drag(120, 78, Y.body)
    expect(item('p').transition?.align).toBe('end')
    drag(80, 101, Y.body)
    expect(item('p').transition).toEqual({ to: 'q', kind: 'dissolve', length: 40 })
  })
  it('Escape gives a drag up, and a locked track keeps it', async () => {
    await show(pair())
    down(119, Y.body), move(140, Y.body)
    fireEvent.keyDown(window, { key: 'Escape' })
    up(140, Y.body)
    expect(posts).toEqual([])
    cleanup()
    await show([{ ...pair()[0]!, locked: true }])
    drag(119, 140, Y.body)
    expect(posts).toEqual([])
  })
  it('Ctrl adds another, and a click on an empty place clears', async () => {
    await show([track('V1', 'video', [clip('p', 0, 100, cut('q')), clip('q', 100, 100, cut('r')), clip('r', 200)])])
    click(100, Y.body)
    click(200, Y.body, { ctrlKey: true })
    expect(useStudio.getState().cuts).toEqual(['p', 'q'])
    click(500, Y.body)
    expect(useStudio.getState().cuts).toEqual([])
  })
})

describe('fade handles', () => {
  it('pull a fade in from the upper left corner and a fade out from the right, the partner with them', async () => {
    await show(base())
    drag(9, 34, Y.handle)
    expect(item('p').fadeIn).toBe(25)
    expect(item('s').fadeIn).toBe(25)
    expect(posts[0]!.description).toBe('Fade')
    drag(191, 171, Y.handle)
    expect(item('q').fadeOut).toBe(20)
    expect(item('t').fadeOut).toBe(20)
  })
  it('back at the corner there is no fade', async () => {
    await show(pair({ fadeIn: 25 }))
    drag(25, 0, Y.handle)
    expect(item('p')).not.toHaveProperty('fadeIn')
  })
  it('are not there at an end with a transition', async () => {
    await show(pair())
    drag(91, 71, Y.handle)
    expect(item('p')).not.toHaveProperty('fadeOut')
  })
})

describe('the menu on a cut', () => {
  const menu = (x: number, y: number) => {
    fireEvent.contextMenu(canvas(), { clientX: x, clientY: y })
    return screen.getByRole('menu')
  }
  it('puts one of the kinds there', async () => {
    await show(pair({}))
    fireEvent.click(within(menu(101, Y.name)).getByText('Push'))
    expect(item('p').transition).toEqual({ to: 'q', kind: 'push', length: 21 })
  })
  it('changes the one there, keeping its length, or takes it away', async () => {
    await show(pair(cut('q', 40, { align: 'end' })))
    fireEvent.click(within(menu(90, Y.body)).getByText('Wipe'))
    expect(item('p').transition).toEqual({ to: 'q', kind: 'wipe', length: 40, align: 'end' })
    fireEvent.click(within(menu(90, Y.body)).getByText('Remove transition'))
    expect(item('p').transition).toBeUndefined()
  })
  it('is the clip’s own away from a cut', async () => {
    await show(pair())
    expect(within(menu(50, Y.body)).queryByText('Dissolve')).toBeNull()
  })
})

describe('the library', () => {
  it('a tile dropped near a cut lands on it, and nowhere else', async () => {
    await show(pair({}))
    const data = { types: [CUT_DRAG_TYPE], getData: (k: string) => (k === CUT_DRAG_TYPE ? JSON.stringify({ kind: 'zoom' }) : ''), files: [], dropEffect: '' }
    const drop = (x: number, y: number) => {
      const e = Object.assign(new MouseEvent('drop', { bubbles: true, cancelable: true, clientX: x, clientY: y }), { dataTransfer: data })
      act(() => void canvas().dispatchEvent(e))
    }
    drop(210, Y.body)
    expect(item('q').transition).toMatchObject({ to: 'r', kind: 'zoom' })
    drop(600, Y.body)
    expect(posts).toHaveLength(1)
  })
  it('a tile let go on a locked track says so, not that there is no cut', async () => {
    await show([{ ...pair({})[0]!, locked: true }])
    const data = { types: [CUT_DRAG_TYPE], getData: () => JSON.stringify({ kind: 'zoom' }), files: [], dropEffect: '' }
    const at = (kind: string) => act(() => void canvas().dispatchEvent(Object.assign(new MouseEvent(kind, { bubbles: true, cancelable: true, clientX: 210, clientY: Y.body }), { dataTransfer: data })))
    at('dragover')
    at('drop')
    expect(posts).toEqual([])
    expect(useStudio.getState().toast).toBe('That track is locked. Unlock it to change its transitions.')
  })
  it('the + goes to all chosen cuts', async () => {
    await open(pair({}), { selection: ['p', 'q', 'r'] })
    render(<TransitionsPanel />)
    const add = screen.getByRole('button', { name: /^Add Whip/ })
    expect(add.getAttribute('title')).toBe('Add to 2 chosen cuts')
    fireEvent.click(add)
    expect([item('p').transition?.kind, item('q').transition?.kind]).toEqual(['whip', 'whip'])
  })
  it('has the transitions an agent wrote, the project’s and the kept ones; a kept one is copied in first', async () => {
    await open(pair({}), { selection: ['p', 'q'] })
    render(<TransitionsPanel />)
    await screen.findByText('Ink')
    expect(screen.queryByText('Glow')).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: /^Add Iris/ }))
    await vi.waitFor(() => expect(item('p').transition).toEqual({ to: 'q', kind: 'effects/iris.html', length: 30 }))
    // The default is for every project, so a page of one is not offered as it.
    fireEvent.contextMenu(document.querySelector('[data-kind="effects/ink.html"]')!)
    expect(screen.queryByText('Use as the default')).toBeNull()
  })
  it('an agent’s transition into a scene says that it dissolves there; into a clip it says nothing', async () => {
    const scene = { id: 'n', type: 'scene', start: 200, version: 1, duration: 100, src: 'scenes/n.tsx', props: {}, transform: T }
    await open([track('V1', 'video', [clip('p', 0, 100), clip('q', 100, 100), scene as never])], { selection: ['q', 'n'] })
    render(<TransitionsPanel />)
    await screen.findByText('Ink')
    fireEvent.click(screen.getByRole('button', { name: /^Add Ink/ }))
    expect(item('q').transition?.to).toBe('n')
    expect(useStudio.getState().toast).toBe('This transition does not work on scenes, so it dissolves here.')
    act(() => useStudio.setState({ selection: ['p', 'q'], cuts: [], toast: null }))
    fireEvent.click(screen.getByRole('button', { name: /^Add Ink/ }))
    expect(item('p').transition?.to).toBe('q')
    expect(useStudio.getState().toast).toBeNull()
  })
  it('a right-click makes a kind the default', async () => {
    await open(pair({}))
    render(<TransitionsPanel />)
    fireEvent.contextMenu(document.querySelector('[data-kind=push]')!)
    fireEvent.click(screen.getByText('Use as the default'))
    expect(document.querySelector('[data-kind=push]')!.textContent).toContain('Default')
    expect(JSON.parse(localStorage.getItem('ovs.cuts.default')!)).toEqual({ kind: 'push' })
  })
})

describe('the inspector', () => {
  it('changes the kind, its settings, the length, the place and the sound', async () => {
    await open(pair(), { cuts: ['p'] })
    render(<CutInspector />)
    fireEvent.change(screen.getByLabelText('Kind'), { target: { value: 'wipe' } })
    fireEvent.change(screen.getByLabelText('Direction'), { target: { value: 'down' } })
    fireEvent.click(within(screen.getByRole('radiogroup', { name: 'Place' })).getByRole('radio', { name: 'Before' }))
    fireEvent.click(screen.getByLabelText('Crossfade the sound'))
    const field = screen.getByTestId('prop-cut-length-field')
    expect((field as HTMLInputElement).value).toBe('1.33')
    fireEvent.change(field, { target: { value: '2' } })
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(item('p').transition).toEqual({ to: 'q', kind: 'wipe', length: 60, align: 'end', sound: false, settings: { direction: 'down' } })
    fireEvent.click(screen.getByLabelText('Crossfade the sound'))
    expect(item('p').transition).not.toHaveProperty('sound')
  })
  it('has a page’s own settings, by the names its header gives them', async () => {
    await open(pair(cut('q', 40, { kind: 'effects/ink.html' })), { cuts: ['p'], lang: 'ko' })
    render(<CutInspector />)
    await screen.findByText('방울 크기')
    expect(screen.getAllByText('잉크').length).toBeGreaterThan(0)
    expect(screen.queryByText('progress')).toBeNull()
    fireEvent.click(screen.getByLabelText('hard'))
    const field = screen.getByTestId('prop-cut-size-field')
    fireEvent.change(field, { target: { value: '1.5' } })
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(item('p').transition!.settings).toEqual({ hard: true, size: 1.5 })
  })
  it('says for how long a picture stands still', async () => {
    await open([track('V1', 'video', [clip('p', 0, 100, { in: 800, out: 900, ...cut('q', 60) }), clip('q', 100)])], { cuts: ['p'] })
    render(<CutInspector />)
    expect(screen.getByText(/first clip: it stands still for 1 s/)).toBeTruthy()
  })
  it('sets fades in seconds; an end with a transition has none', async () => {
    await open(pair(), { selection: ['p'] })
    render(<FadeRows />)
    const field = screen.getByTestId('prop-fade-in-field')
    fireEvent.change(field, { target: { value: '0.5' } })
    fireEvent.keyDown(field, { key: 'Enter' })
    expect(item('p').fadeIn).toBe(15)
    expect((screen.getByTestId('prop-fade-out-field') as HTMLInputElement).disabled).toBe(true)
  })
})

describe('what an edit without a place means', () => {
  const seq = (tracks: Track[]): Sequence => ({ ...createProject('T').sequence, id: 's', tracks })
  it('the chosen transitions, the cuts between chosen clips, the nearer end of a chosen clip, the playhead', () => {
    const s = seq(pair())
    const meant = (o: Partial<{ cuts: string[]; selection: string[]; playhead: number }>) => jointsMeant(s, { cuts: [], selection: [], playhead: 0, ...o }).map((j) => j.at)
    expect(meant({ cuts: ['p'], playhead: 200 })).toEqual([100])
    expect(meant({ selection: ['p', 'q', 'r'] })).toEqual([100, 200])
    expect(meant({ selection: ['q'], playhead: 190 })).toEqual([200])
    expect(meant({ playhead: 160 })).toEqual([200])
  })
  it('locked tracks are left out of every edit', () => {
    const s = seq([{ ...pair()[0]!, locked: true }])
    expect(jointsMeant(s, { cuts: [], selection: [], playhead: 0 })).toEqual([])
    expect(putCutOps(s, jointsOf(s.tracks[0]!), { kind: 'dissolve' }, 30, true)).toEqual([])
    expect(changeCutOps(s, ['p'], null, true)).toEqual([])
  })
  it('the usual one keeps the settings it was given', async () => {
    setDefaultCut({ kind: 'dip', settings: { color: '#ffffff' } })
    await show(pair({}), { playhead: 100 })
    key('t', { ctrlKey: true })
    expect(item('p').transition).toEqual({ to: 'q', kind: 'dip', length: 30, settings: { color: '#ffffff' } })
  })
})

describe('drawing', () => {
  /** A canvas that writes down what is filled, and in what colour. */
  function recorder() {
    const fills: [string, ...number[]][] = []
    const texts: string[] = []
    const ctx: any = new Proxy({ globalAlpha: 1, fillStyle: '', measureText: (t: string) => ({ width: t.length * 6 }), fillRect: (...a: number[]) => fills.push([ctx.fillStyle, ...a]), fillText: (t: string) => texts.push(t) }, {
      get: (o: any, k) => (k in o ? o[k] : () => undefined),
      set: (o: any, k, v) => ((o[k] = v), true),
    })
    return { ctx, fills, texts }
  }
  const rows = [{ kind: 'track', track: 0, top: 0, height: 60 }] as never
  const view = { startFrame: 0, framesPerPx: 1, scrollY: 0 }
  it('names a transition where it fits, and marks in amber where a picture stands still', () => {
    const { ctx, fills, texts } = recorder()
    draw(ctx, view, pair(cut('q', 80)), rows, { width: 800, height: 200, cuts: { name: () => 'Dissolve', held: () => ({ from: 12, to: 0 }) } })
    expect(texts).toContain('Dissolve')
    expect(fills).toContainEqual([DARK_PALETTE.locked, 128, expect.any(Number), 12, 3])
  })
  it('a clip that is dragged away takes its transition off the cut', () => {
    const { ctx, texts } = recorder()
    const tracks = pair(cut('q', 80))
    const p = tracks[0]!.items[0]!
    draw(ctx, view, tracks, rows, { width: 800, height: 200, cuts: { name: () => 'Dissolve' }, drag: { mode: 'move', ghosts: [{ item: p, track: 'V1', start: 400, end: 500, base: 400, held: true }], caught: null, tag: { text: '', x: 0, y: 0 }, newTrack: '' } })
    expect(texts).not.toContain('Dissolve')
  })
})

describe('what an edit of the clips does to a transition', () => {
  const plays = () => jointsOf(now().tracks[0]!).filter((j) => j.on).map((j) => [j.from.id, j.to.id, j.at])
  it('it goes along when both move, waits when they part, and plays again when they meet', async () => {
    await show(pair(), { selection: ['p', 'q', 'r'] })
    drag(50, 90, Y.name)
    expect(plays()).toEqual([['p', 'q', 140]])
    click(600, Y.body)
    // The second alone, off and back again.
    const to = async (id: string, start: number) => {
      const op = { op: 'moveItem', sequence: 's', item: id, track: 'V1', start, expect: item(id).version }
      await act(async () => void useStudio.getState().handleEvent({ type: 'ops', actor: { kind: 'human', name: 'x' }, ops: [op], touched: {}, rev: ++rev } as never))
    }
    await to('r', 900)
    await to('q', 300)
    expect(plays()).toEqual([])
    expect(item('p').transition?.to).toBe('q')
    await to('q', 140)
    expect(plays()).toEqual([['p', 'q', 140]])
  })
  it('a split leaves it at the cut it was on, and a new cut inside is hard', async () => {
    await show(pair(), { selection: ['p'], playhead: 50 })
    key('b', { ctrlKey: true })
    const parts = now().tracks[0]!.items
    expect(parts).toHaveLength(4)
    expect(plays()).toEqual([[parts[1]!.id, 'q', 100]])
    expect((parts[0] as ClipItem).transition).toBeUndefined()
  })
  it('deleting the clip after it leaves a hard cut to whatever closes up', async () => {
    await show(pair(), { selection: ['q'] })
    key('Delete', { shiftKey: true })
    expect(now().tracks[0]!.items.map((i) => [i.id, i.start])).toEqual([['p', 0], ['r', 100]])
    expect(plays()).toEqual([])
  })
})
