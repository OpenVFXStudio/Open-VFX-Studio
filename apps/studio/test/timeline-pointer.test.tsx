// The pointer, the keys, the toolbar and the menus on the timeline, as the user has them: every edit through /api/ops.
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { createProject, itemEnd, type ClipItem, type Op, type Sequence, type Track } from '@ovs/project'
import { ProjectBar, Toast } from '../src/panels/Layout'
import { Timeline } from '../src/timeline/Timeline'
import { refused } from './publicOps'
import { remove } from '../src/timeline/act'
import { COMMANDS, commandFor, keySpec, shortcutList, tooltip, type Command } from '../src/timeline/commands'
import { useStudio } from '../src/store'
import { MESSAGES } from '../src/i18n/prefs'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, start: number, len = 100, o: Partial<ClipItem> = {}): ClipItem => ({ id, type: 'clip', start, version: 1, asset: 'a', in: 100, out: 100 + len, volumeDb: 0, transform: T, ...o })
const track = (id: string, kind: Track['kind'], items: ClipItem[], o: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items, ...o })
const posts: { url: string; body: { ops: Op[] } }[] = []
const edits = () => posts.filter((p) => p.url === '/api/ops')

// Rows from the top: V2 (28 px at the small size), V1, the divider, A1. The canvas is 800 px wide, one frame a pixel.
const Y = { v2: 26 + 14, v1: 26 + 28 + 14, a1: 26 + 56 + 6 + 14, below: 26 + 56 + 6 + 28 + 20 }
let seq: Sequence
let rev = 0
async function open(tracks: Track[], extra: Partial<ReturnType<typeof useStudio.getState>> = {}) {
  rev = 0
  const p = createProject('T')
  seq = { ...p.sequence, id: 's', tracks }
  const a = { id: 'a', path: 'a.mp4', kind: 'video' as const, durationFrames: 900, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} }
  const project = { ...p.project, assets: { a }, sequenceIds: ['s'], mainSequence: 's' }
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (init?.method === 'POST') {
      const body = JSON.parse(init.body ?? '{}')
      posts.push({ url: u, body })
      const why = u === '/api/ops' ? refused(body.ops) : null
      if (why) return new Response(JSON.stringify({ error: { code: 'Invalid', message: why } }), { status: 400 })
      // The core's echo, so nothing waits into the next test.
      if (u === '/api/ops') useStudio.getState().handleEvent({ type: 'ops', actor: body.actor, ops: body.ops, touched: {}, clientBatchId: body.clientBatchId, rev: ++rev } as never)
      return ok({ rev, touched: {}, undone: 1, conflicts: [] })
    }
    if (u === '/api/project') return ok({ dir: '/p', project, rev: 0 })
    if (u.startsWith('/api/sequence/')) return ok({ ...seq, rev: 0 })
    return ok({ jobs: [], comments: [], agents: [], entries: [], runs: [] })
  })
  await useStudio.getState().load()
  useStudio.setState({ lang: 'en', selection: [], playhead: 0, tool: 'select', snapping: true, linking: true, closeGaps: false, clipboard: null, toast: null, range: null, ...extra })
}
const now = () => useStudio.getState().sequences.get('s')!
const at = (id: string) => now().tracks.flatMap((t) => t.items.filter((i) => i.id === id).map((i) => [t.id, i.start, itemEnd(i)]))[0]
const base = () => [track('V1', 'video', [clip('p', 0, 100, { link: 'l' }), clip('q', 100), clip('r', 300)]), track('V2', 'video', [clip('o', 450, 50)]), track('A1', 'audio', [clip('s', 0, 100, { link: 'l' })])]

const canvas = () => screen.getByTestId('timeline-canvas')
const key = (k: string, o: object = {}) => fireEvent.keyDown(screen.getByTestId('timeline'), { key: k, ...o })
const down = (x: number, y: number, o: object = {}) => fireEvent.pointerDown(canvas(), { clientX: x, clientY: y, pointerId: 1, button: 0, ...o })
const move = (x: number, y: number, o: object = {}) => fireEvent.pointerMove(canvas(), { clientX: x, clientY: y, pointerId: 1, ...o })
const up = (x: number, y: number, o: object = {}) => fireEvent.pointerUp(canvas(), { clientX: x, clientY: y, pointerId: 1, ...o })
const drag = (from: [number, number], to: [number, number], o: object = {}) => {
  down(...from, o)
  move(from[0] + 5, from[1], o)
  move(...to, o)
  up(...to, o)
}

beforeEach(() => {
  posts.length = 0
  localStorage.clear()
  localStorage.setItem('ovs.timeline.rowSize', 's')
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

async function show(extra: Parameters<typeof open>[1] = {}, tracks = base()) {
  await open(tracks, extra)
  render(<Timeline />)
  // The rows' size as the headers' menu would set it: found by where a click lands.
  down(150, Y.v1)
  up(150, Y.v1)
  const hit = useStudio.getState().selection[0]
  useStudio.setState({ selection: [], ...extra })
  return hit
}

describe('selecting', () => {
  it('a click takes the clip and its partner; Ctrl and Shift add and take away; an empty place clears', async () => {
    await show()
    down(50, Y.v1), up(50, Y.v1)
    expect(useStudio.getState().selection).toEqual(['p', 's'])
    down(150, Y.v1, { ctrlKey: true }), up(150, Y.v1, { ctrlKey: true })
    expect(useStudio.getState().selection).toEqual(['q', 'p', 's'])
    down(50, Y.v1, { shiftKey: true }), up(50, Y.v1, { shiftKey: true })
    expect(useStudio.getState().selection).toEqual(['q'])
    down(250, Y.v1), up(250, Y.v1)
    expect(useStudio.getState().selection).toEqual([])
  })
  it('a click on one of several leaves only that one; with linking off the partner stays out', async () => {
    await show({ linking: false })
    useStudio.setState({ selection: ['p', 'q'] })
    down(50, Y.v1), up(50, Y.v1)
    expect(useStudio.getState().selection).toEqual(['p'])
  })
  it('a box from an empty place takes what it touches; Escape gives the old selection back', async () => {
    await show()
    down(250, Y.v1), move(320, Y.v1), up(320, Y.v1)
    expect(useStudio.getState().selection).toEqual(['r'])
    down(700, Y.v2, { shiftKey: true }), move(120, Y.v1, { shiftKey: true })
    expect([...useStudio.getState().selection].sort()).toEqual(['o', 'q', 'r'])
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(useStudio.getState().selection).toEqual(['r'])
    expect(edits()).toEqual([])
  })
})

describe('the line around the timeline', () => {
  it('is the only one: the app’s focus outline, which stays on after a key, does not show on it', () => {
    const css = readFileSync(resolve(__dirname, '../src/styles.css'), 'utf8')
    expect(css).toMatch(/\.timeline-wrap:focus-visible \{\s*outline: none;\s*\}/)
  })
  it('shows when Tab brings the keyboard there, and never after a press of the pointer, whatever keys follow', async () => {
    await show()
    const el = screen.getByTestId('timeline')
    const lit = () => el.hasAttribute('data-keyboard')
    const blur = () => act(() => el.blur())
    blur()
    fireEvent.keyDown(document.body, { key: 'Tab' })
    act(() => el.focus())
    expect(lit()).toBe(true)
    down(150, Y.v1), up(150, Y.v1)
    expect(lit()).toBe(false)
    key('v')
    // A button of the toolbar gives the focus back.
    blur()
    act(() => el.focus())
    expect(lit()).toBe(false)
    fireEvent.keyDown(document.body, { key: 'Tab', altKey: true })
    blur()
    act(() => el.focus())
    expect(lit()).toBe(false)
  })
})

describe('dragging', () => {
  it('moves the whole selection as one edit and snaps to a cut', async () => {
    await show()
    useStudio.setState({ selection: ['r', 'o'] })
    drag([350, Y.v1], [255, Y.v1])
    expect([at('r'), at('o')]).toEqual([['V1', 200, 300], ['V2', 350, 400]])
    expect(edits()).toHaveLength(1)
  })
  it('several chosen clips move together, also held by an edge', async () => {
    await show()
    useStudio.setState({ selection: ['r', 'o'] })
    drag([302, Y.v1], [322, Y.v1], { altKey: true })
    expect([at('r'), at('o')]).toEqual([['V1', 320, 420], ['V2', 470, 520]])
  })
  /** Shows the timeline and collects the words it draws. */
  const spoken = async () => {
    const words: string[] = []
    HTMLCanvasElement.prototype.getContext = (() => new Proxy({}, { get: (o: any, k) => (k in o ? o[k] : (...a: unknown[]) => (k === 'fillText' && words.push(String(a[0])), k === 'measureText' ? { width: 10 } : undefined)), set: (o: any, k, v) => ((o[k] = v), true) })) as never
    await show({}, [track('V1', 'video', [clip('p', 0), clip('q', 100)]), track('V2', 'video', []), track('A1', 'audio', [clip('x', 0), clip('y', 100)])])
    return { words, frame: () => act(() => new Promise<void>((r) => setTimeout(r, 40))) }
  }
  it('the tag says that the source ran out; nothing more is said at the drop', async () => {
    const { words, frame } = await spoken()
    down(198, Y.v1)
    move(190, Y.v1)
    // 900 frames, and the clip shows from 100 on: its end can go to 900.
    move(1600, Y.v1, { altKey: true })
    await frame()
    expect(words).toContain("End of the clip's footage")
    up(1600, Y.v1, { altKey: true })
    expect(at('q')).toEqual(['V1', 100, 900])
    expect(useStudio.getState().toast).toBeNull()
  })
  it('the tag says which track keeps a ripple from closing up', async () => {
    const { words, frame } = await spoken()
    useStudio.setState({ tool: 'ripple' })
    down(3, Y.v1)
    move(20, Y.v1)
    move(40, Y.v1, { altKey: true })
    await frame()
    expect(words.some((w) => w.endsWith('· A1 is in the way'))).toBe(true)
    key('Escape')
    up(40, Y.v1)
  })
  it('a ripple that a track held up says so at the drop, and one press leaves that track out and closes the gap', async () => {
    await spoken()
    render(<Toast />)
    useStudio.setState({ tool: 'ripple' })
    drag([3, Y.v1], [43, Y.v1], { altKey: true })
    expect(at('q')).toEqual(['V1', 100, 200])
    expect(useStudio.getState().toast).toBe('The gap could not close all the way: a clip on track A1 is in the way. Closing it turns Follow cuts off for that track.')
    const before = edits().length
    fireEvent.click(screen.getByRole('button', { name: 'Close gap' }))
    await waitFor(() => expect(now().tracks[2]!.ripple).toBe(false))
    expect([at('p'), at('q')]).toEqual([['V1', 0, 60], ['V1', 60, 160]])
    expect([at('x'), at('y')]).toEqual([['A1', 0, 100], ['A1', 100, 200]])
    expect(edits()).toHaveLength(before + 1)
    expect(useStudio.getState().toast).toBeNull()
  })
  /** V1 and two sounds that run past the end of p; the first has less room than the second. */
  const crowd = (): Track[] => [
    track('V1', 'video', [clip('p', 0), clip('q', 100)]),
    track('V2', 'video', []),
    track('A1', 'audio', [clip('x', 0, 90), clip('y', 100)]),
    track('A2', 'audio', [clip('z', 0, 80), clip('w', 100)]),
    track('A3', 'audio', [clip('u', 50, 100)]),
  ]
  it('several tracks in the way: all are counted, and all are left where they were before the edit', async () => {
    await show({ tool: 'ripple' }, crowd())
    render(<Toast />)
    drag([97, Y.v1], [57, Y.v1], { altKey: true })
    // As far as A1 has room.
    expect([at('p'), at('q'), at('y'), at('w')]).toEqual([['V1', 0, 60], ['V1', 90, 190], ['A1', 90, 190], ['A2', 90, 190]])
    expect(useStudio.getState().toast).toBe('The gap could not close all the way: clips on 2 tracks are in the way. Closing it turns Follow cuts off for them.')
    fireEvent.click(screen.getByRole('button', { name: 'Close gap' }))
    await waitFor(() => expect(at('q')).toEqual(['V1', 60, 160]))
    expect([at('y'), at('w')]).toEqual([['A1', 100, 200], ['A2', 100, 200]])
    expect(now().tracks.map((t) => t.ripple)).toEqual([undefined, undefined, false, false, undefined])
    expect(edits()).toHaveLength(2)
  })
  it('the tag counts them too', async () => {
    const { words, frame } = await spoken()
    act(() => useStudio.setState({ tool: 'ripple', sequences: new Map([['s', { ...now(), tracks: crowd() }]]) }))
    down(97, Y.v1)
    move(80, Y.v1)
    move(57, Y.v1, { altKey: true })
    await frame()
    expect(words.some((w) => w.endsWith('· 2 tracks are in the way'))).toBe(true)
    key('Escape')
    up(57, Y.v1)
  })
  it('the same for Delete and close and for a closed gap', async () => {
    await show({}, [track('V1', 'video', [clip('p', 0), clip('q', 100), clip('r', 200)]), track('V2', 'video', []), track('A1', 'audio', [clip('x', 0, 130), clip('y', 200)])])
    render(<Toast />)
    act(() => useStudio.setState({ selection: ['q'] }))
    act(() => remove(true))
    expect(at('r')).toEqual(['V1', 130, 230])
    fireEvent.click(screen.getByRole('button', { name: 'Close gap (Shift+Del)' }))
    await waitFor(() => expect(at('r')).toEqual(['V1', 100, 200]))
    expect(at('y')).toEqual(['A1', 200, 300])
  })
  it('nothing is offered when a linked clip is in the way: that one should be cut too', async () => {
    await show({ tool: 'ripple', linking: false }, [track('V1', 'video', [clip('p', 0, 100, { link: 'l' }), clip('q', 100)]), track('V2', 'video', []), track('A1', 'audio', [clip('s', 0, 100, { link: 'l' }), clip('y', 100)])])
    render(<Toast />)
    drag([97, Y.v1], [57, Y.v1], { altKey: true })
    expect(useStudio.getState().toast).toBe('The gap could not close all the way: a clip linked to this one is in the way on track A1. Change both together.')
    expect(screen.queryByRole('button', { name: 'Close gap' })).toBeNull()
  })
  it('nothing is offered when leaving the track out would part a clip from its sound', async () => {
    await show({ tool: 'ripple' }, [track('V1', 'video', [clip('p', 0), clip('q', 100, 100, { link: 'l' })]), track('V2', 'video', []), track('A1', 'audio', [clip('x', 0, 90), clip('s', 90, 110, { link: 'l' })])])
    render(<Toast />)
    drag([97, Y.v1], [57, Y.v1], { altKey: true })
    expect([at('q'), at('s')]).toEqual([['V1', 100, 200], ['A1', 90, 200]])
    expect(useStudio.getState().toast).toBe('The gap could not close all the way: a clip on track A1 is in the way.')
  })
  it('a timeline that changed since is left alone', async () => {
    await spoken()
    render(<Toast />)
    useStudio.setState({ tool: 'ripple' })
    drag([3, Y.v1], [43, Y.v1], { altKey: true })
    await act(() => useStudio.getState().applyLocal([{ op: 'moveItem', sequence: 's', item: 'q', start: 300 }]))
    const before = edits().length
    fireEvent.click(screen.getByRole('button', { name: 'Close gap' }))
    expect(useStudio.getState().toast).toBe('The timeline has changed since then. Make the edit again.')
    expect(edits()).toHaveLength(before)
  })
  it('a plain trim that the next clip stops says nothing', async () => {
    await show({}, [track('V1', 'video', [clip('p', 0), clip('q', 130)])])
    drag([98, Y.a1 - 28 - 6 - 28], [160, Y.a1 - 28 - 6 - 28], { altKey: true })
    expect(at('p')).toEqual(['V1', 0, 130])
    expect(useStudio.getState().toast).toBeNull()
  })
  it('a linked clip that had no room to follow is named', async () => {
    // q's sound is on a track that does not follow cuts, right behind another clip.
    await show({ tool: 'ripple' }, [track('V1', 'video', [clip('p', 0), clip('q', 100, 100, { link: 'l' })]), track('V2', 'video', []), track('A1', 'audio', [clip('x', 0), clip('y', 100, 100, { link: 'l' })], { ripple: false })])
    drag([3, Y.v1], [23, Y.v1], { altKey: true })
    expect(at('y')).toEqual(['A1', 100, 200])
    expect(useStudio.getState().toast).toBe('A linked clip on track A1 stayed where it was: there was no room for it to follow.')
  })
  it('Alt frees it from the cuts; so does the switch', async () => {
    await show()
    drag([350, Y.v1], [255, Y.v1], { altKey: true })
    expect(at('r')).toEqual(['V1', 205, 305])
    act(() => useStudio.getState().toggleEdit('snapping'))
    expect(localStorage.getItem('ovs.timeline.snapping')).toBe('0')
    drag([250, Y.v1], [247, Y.v1])
    expect(at('r')).toEqual(['V1', 202, 302])
  })
  it('Space plays nothing while a clip is in hand', async () => {
    await show()
    const heard = vi.fn()
    window.addEventListener('keydown', heard)
    down(50, Y.v1), move(80, Y.v1)
    fireEvent.keyDown(document.body, { key: ' ' })
    expect(heard).not.toHaveBeenCalled()
    up(80, Y.v1)
    fireEvent.keyDown(document.body, { key: ' ' })
    expect(heard).toHaveBeenCalledOnce()
    window.removeEventListener('keydown', heard)
  })

  it('Escape gives a drag up: nothing changes, and the keys do nothing to what is in hand', async () => {
    await show()
    down(350, Y.v1), move(360, Y.v1), move(420, Y.v1)
    fireEvent.keyDown(document.body, { key: 'Delete' })
    fireEvent.keyDown(document.body, { key: 'Escape' })
    up(420, Y.v1)
    expect(edits()).toEqual([])
    expect(useStudio.getState().selection).toEqual(['r'])
  })
  it('beside a side it scrolls: a clip goes on past the end, the playhead stops half a screen after the last clip', async () => {
    await show()
    const start = () => Number(screen.getByTestId('timeline').dataset.startFrame)
    const wait = (ms: number) => act(() => new Promise<void>((r) => setTimeout(r, ms)))
    down(200, 10)
    move(400, 10)
    move(799, 10)
    // As far as it goes, however slow the computer is; and then it stays there.
    await waitFor(() => expect(start()).toBe(100), { timeout: 4000 })
    await wait(100)
    up(799, 10)
    expect(start()).toBe(100)
    down(260, Y.v1)
    move(400, Y.v1)
    move(799, Y.v1)
    await waitFor(() => expect(start()).toBeGreaterThan(200), { timeout: 4000 })
    key('Escape')
    up(799, Y.v1)
  })
  it('an agent that starts to work takes the clip out of the hand', async () => {
    await show()
    down(350, Y.v1), move(420, Y.v1)
    act(() => useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } }))
    up(420, Y.v1)
    act(() => useStudio.setState({ agentWork: { editing: [], stopped: null } }))
    expect(edits()).toEqual([])
  })
  it('a drag on a locked track says why nothing moves', async () => {
    await show({}, base().map((t) => (t.id === 'V2' ? { ...t, locked: true as const } : t)))
    drag([470, Y.v2], [600, Y.v2])
    expect(edits()).toEqual([])
    expect(useStudio.getState().toast).toBe('Track V2 is locked.')
  })
  it('an edge trims; with the ripple tool from anywhere on the clip, and what follows comes along', async () => {
    await show()
    drag([399, Y.v1], [360, Y.v1], { altKey: true })
    expect(at('r')).toEqual(['V1', 300, 361])
    key('t')
    expect(useStudio.getState().tool).toBe('ripple')
    drag([180, Y.v1], [160, Y.v1], { altKey: true })
    expect([at('q'), at('r'), at('o')]).toEqual([['V1', 100, 180], ['V1', 280, 341], ['V2', 430, 480]])
  })
  it('the slip tool changes what the clip shows, not its place', async () => {
    await show()
    key('y')
    drag([150, Y.v1], [180, Y.v1])
    expect(at('q')).toEqual(['V1', 100, 200])
    expect((now().tracks[0]!.items[1] as ClipItem).in).toBe(70)
  })
  it('the blade cuts the clip and its sound where it is pressed; Shift cuts every track', async () => {
    await show()
    key('b')
    down(40, Y.v1), up(40, Y.v1)
    expect(now().tracks.map((t) => t.items.length)).toEqual([4, 1, 2])
    down(470, Y.v2, { shiftKey: true }), up(470, Y.v2, { shiftKey: true })
    expect(now().tracks.map((t) => t.items.length)).toEqual([4, 2, 2])
    key('Escape')
    expect(useStudio.getState().tool).toBe('select')
  })
})

describe('the key diamonds of a chosen clip', () => {
  // q shows its key times 100..199 at frames 100..199; the diamonds stand 7 px over the row's lower edge.
  const D = Y.v1 + 5
  const keyed = () => {
    const x = { keys: [{ f: 120, v: 0 }, { f: 160, v: 10 }] }
    const opacity = { keys: [{ f: 120, v: 0 }, { f: 180, v: 1 }] }
    return [track('V1', 'video', [clip('p', 0), clip('q', 100, 100, { transform: { ...T, x, opacity } })]), track('V2', 'video', [])]
  }
  it('dragged, every key at that frame goes along, in one edit; the clip stays', async () => {
    await show({ selection: ['q'] }, keyed())
    drag([120, D], [130, D])
    expect(edits()).toHaveLength(1)
    const q = now().tracks[0]!.items[1] as ClipItem
    expect(q.start).toBe(100)
    expect(q.transform.x).toEqual({ keys: [{ f: 130, v: 0 }, { f: 160, v: 10 }] })
    expect(q.transform.opacity).toEqual({ keys: [{ f: 130, v: 0 }, { f: 180, v: 1 }] })
  })
  it('catches the playhead, stops at the next key, and a click goes there', async () => {
    await show({ selection: ['q'], playhead: 134 }, keyed())
    drag([120, D], [130, D])
    expect((now().tracks[0]!.items[1] as ClipItem).transform.x).toEqual({ keys: [{ f: 134, v: 0 }, { f: 160, v: 10 }] })
    drag([160, D], [400, D])
    expect((now().tracks[0]!.items[1] as ClipItem).transform.x).toEqual({ keys: [{ f: 134, v: 0 }, { f: 199, v: 10 }] })
    down(180, D), up(180, D)
    expect(useStudio.getState().playhead).toBe(180)
  })
  it('above the diamonds a drag is the clip’s', async () => {
    await show({ selection: ['q'] }, keyed())
    drag([140, Y.v1 - 8], [180, Y.v1 - 8])
    expect(at('q')).toEqual(['V1', 140, 240])
  })
})

describe('the keys', () => {
  it('copy, paste at the playhead, duplicate, cut; what is made is chosen', async () => {
    await show({ selection: ['p', 's'], playhead: 600 })
    key('c', { ctrlKey: true })
    key('v', { ctrlKey: true })
    const made = useStudio.getState().selection
    expect(made).toHaveLength(2)
    expect(made.map((id) => at(id)!.slice(1))).toEqual([[600, 700], [600, 700]])
    key('d', { ctrlKey: true })
    expect(useStudio.getState().selection.map((id) => at(id)!.slice(1))).toEqual([[700, 800], [700, 800]])
    key('x', { ctrlKey: true })
    expect(now().tracks.map((t) => t.items.length)).toEqual([4, 1, 2])
    expect(useStudio.getState().clipboard?.items).toHaveLength(2)
  })
  it('History gets the name of a command whose ops do not say what it was', async () => {
    await show({ selection: ['q'] })
    key('Delete', { shiftKey: true })
    useStudio.setState({ selection: ['o'] })
    key('Delete')
    await waitFor(() => expect(posts.filter((p) => p.url === '/api/ops')).toHaveLength(2))
    expect(posts.filter((p) => p.url === '/api/ops').map((p) => (p.body as { description?: string }).description)).toEqual(['Ripple delete', undefined])
  })

  it('Delete leaves the gap, Shift+Delete closes it, and so does Delete with the switch on', async () => {
    await show({ selection: ['q'] })
    key('Delete')
    expect(at('r')).toEqual(['V1', 300, 400])
    useStudio.setState({ selection: ['p'] })
    key('Delete', { shiftKey: true })
    expect([at('r'), at('s')]).toEqual([['V1', 200, 300], undefined])
    useStudio.setState({ selection: ['r'], closeGaps: true })
    key('Delete')
    expect(at('o')).toEqual(['V2', 250, 300])
  })
  it('S with nothing chosen splits every track; on nothing it says so', async () => {
    await show({ playhead: 50 })
    key('s')
    expect(now().tracks.map((t) => t.items.length)).toEqual([4, 1, 2])
    useStudio.setState({ playhead: 700 })
    key('ㄴ', { code: 'KeyS' })
    expect(useStudio.getState().toast).toBe('There is nothing to split at the playhead.')
  })
  const letGo = () => fireEvent.keyUp(window, { key: '.' })
  it('a held nudge key moves the clip while it is held and is one edit when it is let go', async () => {
    await show({ selection: ['r'] })
    for (let i = 0; i < 8; i++) key('.', { repeat: i > 0 })
    await waitFor(() => expect(at('r')![1]).toBe(308))
    expect(edits()).toEqual([])
    // Shift let go of alone goes on by single frames, in the same edit.
    fireEvent.keyUp(window, { key: 'Shift' })
    key('.', { repeat: true })
    letGo()
    expect(at('r')![1]).toBe(309)
    expect(edits().map((e) => e.body.ops)).toEqual([[{ op: 'moveItem', sequence: 's', item: 'r', start: 309, expect: 1 }]])
    key('.')
    letGo()
    expect(edits()).toHaveLength(2)
  })
  it('a nudge that a neighbour stops says so; back from there answers at once', async () => {
    await show({ selection: ['q'] })
    for (let i = 0; i < 150; i++) key('>', { code: 'Period', shiftKey: true, repeat: i > 0 })
    letGo()
    const [, start, end] = at('q')!
    expect(useStudio.getState().toast).toBe('No more room: the next clip on track V1 is right there.')
    key('<', { code: 'Comma', shiftKey: true })
    letGo()
    expect(at('q')).toEqual(['V1', (start as number) - 10, (end as number) - 10])
  })
  it('gathered nudges go to the clip they were pressed for, not to one chosen meanwhile', async () => {
    await show({ selection: ['r'] })
    const o = at('o')
    key('.')
    key('.', { repeat: true })
    act(() => useStudio.getState().setSelection(['o']))
    letGo()
    expect(at('r')![1]).toBe(302)
    expect(at('o')).toEqual(o)
    act(() => useStudio.getState().setSelection(['r']))
    key('.')
    act(() => useStudio.getState().setSelection(['o']))
    key('.', { repeat: true })
    letGo()
    expect([at('r')![1], at('o')![1]]).toEqual([303, (o![1] as number) + 1])
  })
  it('a held nudge goes with the window’s focus, and before the next edit', async () => {
    await show({ selection: ['r'] })
    key('.')
    fireEvent.blur(window)
    expect(edits()).toHaveLength(1)
    key('>', { code: 'Period', shiftKey: true })
    key('d', { ctrlKey: true })
    act(() => useStudio.getState().setSelection(['r']))
    key('<', { code: 'Comma', shiftKey: true, repeat: true })
    letGo()
    expect(edits().map((e) => e.body.ops[0]!.op)).toEqual(['moveItem', 'moveItem', 'addItem', 'moveItem'])
    // From where the edit before had put it, not both steps again.
    expect(at('r')![1]).toBe(301)
  })
  it('selects all, goes from cut to cut, links and unlinks, detaches the sound and puts a pair back in sync', async () => {
    await show()
    key('a', { ctrlKey: true })
    expect(useStudio.getState().selection).toHaveLength(5)
    key('ArrowDown'), key('ArrowDown')
    expect(useStudio.getState().playhead).toBe(200)
    key('ArrowUp')
    expect(useStudio.getState().playhead).toBe(100)
    useStudio.setState({ selection: ['p', 's'] })
    key('l', { ctrlKey: true, shiftKey: true })
    expect((now().tracks[0]!.items[0] as ClipItem).link).toBeUndefined()
    useStudio.setState({ selection: ['s'] })
    key('.')
    await new Promise((r) => setTimeout(r, 150))
    useStudio.setState({ selection: ['p', 's'] })
    key('l', { ctrlKey: true })
    expect(at('s')).toEqual(['A1', 1, 101])
  })
  it('J K L and the arrows play and step from the timeline too: the preview gets them, once each', async () => {
    const got: string[] = []
    await open(base())
    render(
      <>
        <div data-testid="preview" tabIndex={0} onKeyDown={(e) => (got.push((e.shiftKey ? 'shift+' : '') + e.key), e.preventDefault())} />
        <Timeline />
      </>,
    )
    key('l', { code: 'KeyL' })
    key('ㅏ', { code: 'KeyK' })
    key('ArrowRight')
    key('ArrowLeft', { shiftKey: true })
    key('l', { code: 'KeyL', ctrlKey: true })
    fireEvent.keyDown(screen.getByTestId('preview'), { key: 'j', code: 'KeyJ' })
    expect(got).toEqual(['l', 'k', 'ArrowRight', 'shift+ArrowLeft', 'j'])
  })
  /** Something in a panel that has the focus. */
  const inPanel = (html: string, panel = 'inspector') => {
    const box = document.body.appendChild(document.createElement('div'))
    box.innerHTML = `<section data-panel="${panel}">${html}</section>`
    const el = box.querySelector<HTMLElement>('section > *')!
    el.focus()
    return { el, press: (k: string, o: object = {}) => fireEvent.keyDown(el, { key: k, ...o }), away: () => box.remove() }
  }
  it('leaves a panel the keys its lists and buttons use: Delete, the arrows, Home, Enter, select all, copy', async () => {
    await show({ selection: ['q'], playhead: 150 })
    for (const panel of ['library', 'inspector']) {
      const p = inPanel('<button>x</button>', panel)
      for (const k of ['Delete', 'Backspace', 'ArrowLeft', 'ArrowDown', 'Home', 'End', 'Enter']) p.press(k)
      p.press('Delete', { shiftKey: true })
      for (const k of ['a', 'c', 'x', 'v']) p.press(k, { ctrlKey: true })
      p.away()
    }
    expect(edits()).toEqual([])
    expect([useStudio.getState().playhead, useStudio.getState().selection, useStudio.getState().clipboard]).toEqual([150, ['q'], null])
  })
  it('select all never marks the words of the whole window; a text field keeps it', async () => {
    await show({ selection: ['q'] })
    for (const [html, taken] of [['<button>x</button>', true], ['<input type="radio">', true], ['<input type="text">', false]] as const) {
      const p = inPanel(html)
      // fireEvent says false when the browser's own meaning was put aside.
      expect(p.press('a', { ctrlKey: true }), html).toBe(!taken)
      p.away()
    }
    expect(useStudio.getState().selection).toEqual(['q'])
  })
  it('every other key works from a panel too, from a slider as from a button, never from a text field', async () => {
    await show({ playhead: 150 })
    for (const html of ['<input type="range">', '<button>x</button>']) {
      const p = inPanel(html)
      p.press('b')
      expect(useStudio.getState().tool).toBe('blade')
      p.press('v')
      p.press('i')
      expect(useStudio.getState().range?.in).toBe(150)
      act(() => useStudio.setState({ range: null }))
      p.away()
    }
    const field = inPanel('<input type="text">')
    for (const k of ['b', 's', 'i', 'q']) field.press(k)
    field.away()
    expect([useStudio.getState().tool, useStudio.getState().range, edits().length]).toEqual(['select', null, 0])
    const p = inPanel('<input type="range">')
    p.press('s')
    p.away()
    expect(edits()).toHaveLength(1)
  })
  it('Escape in a panel gives the timeline the keys back and leaves the selection; one that something there used does not', async () => {
    await show({ selection: ['q'] })
    const wait = () => act(() => new Promise((r) => setTimeout(r, 5)))
    for (const html of ['<input type="range">', '<button>x</button>', '<input type="text">']) {
      const p = inPanel(html)
      p.press('Escape')
      await wait()
      expect(document.activeElement).toBe(screen.getByTestId('timeline'))
      p.away()
    }
    expect(useStudio.getState().selection).toEqual(['q'])
    const p = inPanel('<input type="text">')
    p.el.addEventListener('keydown', (e) => e.preventDefault())
    p.press('Escape')
    await wait()
    expect(document.activeElement).toBe(p.el)
    p.away()
    key('Escape')
    expect(useStudio.getState().selection).toEqual([])
  })
  it('stays out of a text field, a dialog and marked words', async () => {
    await show({ selection: ['q'] })
    const field = document.body.appendChild(document.createElement('input'))
    fireEvent.keyDown(field, { key: 'Delete' })
    field.remove()
    const dialog = document.body.appendChild(document.createElement('div'))
    dialog.setAttribute('aria-modal', 'true')
    key('Delete')
    dialog.remove()
    expect(edits()).toEqual([])
    key('Delete')
    expect(edits()).toHaveLength(1)
  })
})

describe('the toolbar and the menus', () => {
  it('buttons show what is on, say their key and grey out what cannot be done', async () => {
    await show()
    const bar = within(screen.getByRole('toolbar', { name: 'Timeline tools' }))
    const blade = bar.getByRole('button', { name: 'Blade' })
    expect(blade.title).toBe('Blade (B)')
    expect(blade.getAttribute('aria-pressed')).toBe('false')
    fireEvent.click(blade)
    expect(blade.getAttribute('aria-pressed')).toBe('true')
    expect(screen.getByText('Click where to cut. Shift cuts every track')).toBeTruthy()
    expect(bar.getByRole('button', { name: 'Delete' }).getAttribute('aria-disabled')).toBe('true')
    act(() => useStudio.setState({ selection: ['q'] }))
    fireEvent.click(bar.getByRole('button', { name: 'Delete and close the gap' }))
    expect(at('r')).toEqual(['V1', 200, 300])
  })
  it('a button splits at the playhead, and says its key', async () => {
    await show({ playhead: 50 })
    const split = within(screen.getByRole('toolbar', { name: 'Timeline tools' })).getByRole('button', { name: 'Split at playhead' })
    expect(split.title).toMatch(/^Split at playhead \(S\b/)
    const before = now().tracks.flatMap((t) => t.items).length
    fireEvent.click(split)
    await waitFor(() => expect(now().tracks.flatMap((t) => t.items).length).toBeGreaterThan(before))
  })
  it('an empty place: paste there, close the gap, add a marker', async () => {
    await show()
    const menu = () => {
      fireEvent.contextMenu(canvas(), { clientX: 250, clientY: Y.v1 })
      return within(screen.getAllByRole('menu').at(-1)!)
    }
    expect(menu().getByRole('menuitem', { name: 'Paste here' }).getAttribute('aria-disabled')).toBe('true')
    fireEvent.click(menu().getByRole('menuitem', { name: 'Add marker here' }))
    expect(now().markers.map((k) => k.at)).toEqual([250])
    fireEvent.click(menu().getByRole('menuitem', { name: 'Close this gap' }))
    expect([at('r'), at('o')]).toEqual([['V1', 200, 300], ['V2', 350, 400]])
  })
  it('Paste here goes onto the track that was clicked, though its own is free there; a sound keeps to the sound tracks', async () => {
    await show({ selection: ['q'] })
    const pasteAt = (y: number) => {
      fireEvent.contextMenu(canvas(), { clientX: 600, clientY: y })
      fireEvent.click(within(screen.getAllByRole('menu').at(-1)!).getByRole('menuitem', { name: 'Paste here' }))
      return useStudio.getState().selection.map((id) => at(id))
    }
    key('c', { ctrlKey: true })
    expect(pasteAt(Y.v2)).toEqual([['V2', 600, 700]])
    useStudio.setState({ selection: ['s'] })
    key('c', { ctrlKey: true })
    expect(pasteAt(Y.v1).map((x) => x?.[0])).toEqual(['V1', 'A1'])
  })
  it('a clip: put a pair back in sync only while it is out of it', async () => {
    const late = base().map((t) => (t.id === 'A1' ? { ...t, items: [clip('s', 3, 100, { link: 'l' })] } : t))
    await show({}, late)
    // From the picture too: it is the sound that moves.
    fireEvent.contextMenu(canvas(), { clientX: 50, clientY: Y.v1 })
    fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitem', { name: 'Put back in sync' }))
    expect(at('s')).toEqual(['A1', 0, 100])
    cleanup()
    render(<Timeline />)
    fireEvent.contextMenu(canvas(), { clientX: 50, clientY: Y.a1 })
    expect(within(screen.getByRole('menu')).queryByRole('menuitem', { name: 'Put back in sync' })).toBeNull()
  })
  it('Edit in the title bar runs the same commands and ticks the switches', async () => {
    await open(base(), { selection: ['q'] })
    render(<ProjectBar />)
    fireEvent.click(screen.getByRole('menuitem', { name: 'Edit' }))
    const menu = within(screen.getByRole('menu'))
    expect(menu.getByRole('menuitemcheckbox', { name: /Snapping/ }).getAttribute('aria-checked')).toBe('true')
    expect(menu.getByRole('menuitem', { name: /^Paste(?! settings)/ }).getAttribute('aria-disabled')).toBe('true')
    fireEvent.click(menu.getByRole('menuitem', { name: /Duplicate/ }))
    expect(now().tracks[0]!.items).toHaveLength(4)
  })
})

describe('the table of commands', () => {
  const all = COMMANDS as readonly Command[]
  it('has each id once, and each key once but for those of a file in the viewer', () => {
    expect(new Set(all.map((c) => c.id)).size).toBe(all.length)
    for (const of of [all.filter((c) => !c.when), all.filter((c) => c.when)]) {
      const keys = of.flatMap((c) => c.keys ?? [])
      expect(new Set(keys).size).toBe(keys.length)
    }
  })
  it('names every command in both languages, and lists every key', () => {
    for (const lang of ['en', 'ko'] as const) {
      for (const c of all) expect(c.title(MESSAGES[lang])).toBeTruthy()
      const listed = shortcutList(MESSAGES[lang]).flatMap((g) => g.rows.map((r) => r.id))
      expect(all.filter((c) => c.keys && !['closeProject', 'record', 'recordVoice'].includes(c.id) && !listed.includes(c.id))).toEqual([])
    }
    expect(tooltip('ripple', MESSAGES.ko)).toBe('밀면서 다듬기 (T)')
  })
  it('reads a key by its letter, and by its place where the letter is not a Latin one', () => {
    const press = (key: string, code: string, o = {}) => ({ key, code, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...o })
    expect(keySpec(press('z', 'KeyW'))).toBe('z')
    expect(commandFor(press('ㅠ', 'KeyB'))?.id).toBe('blade')
    expect(commandFor(press('Process', 'KeyV'))?.id).toBe('select')
    expect(commandFor(press('Z', 'KeyZ', { shiftKey: true }))?.id).toBe('fit')
    expect(commandFor(press('>', 'Period', { shiftKey: true }))?.id).toBe('nudgeOn10')
    expect(commandFor(press('+', 'Equal', { shiftKey: true, ctrlKey: true }))?.id).toBe('zoomIn')
    expect(commandFor(press('Delete', 'Delete', { shiftKey: true }))?.id).toBe('deleteClose')
    expect(commandFor(press('v', 'KeyV', { altKey: true }))?.id).toBe('pasteSettings')
    expect(commandFor(press('d', 'KeyD', { altKey: true }))).toBeUndefined()
  })
})
