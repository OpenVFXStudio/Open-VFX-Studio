// Spec 2026-12-12-hide-track-blur-area: the track's off switch on its header, blur items in the VFX tab, the preview's
// box editor and the timeline's labels.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { createProject, type Op, type Track } from '@ovs/project'
import { Timeline } from '../src/timeline/Timeline'
import { addBlurOps, blurTrack } from '../src/blur'
import { VfxPanel } from '../src/panels/VfxPanel'
import { Inspector } from '../src/workspace/Inspector'
import { BlurEditor } from '../src/preview/BlurEditor'
import { canDropOn } from '../src/timeline/interactions'
import { itemLabel } from '../src/timeline/draw'
import { layersAt } from '../src/preview/player'
import { useStudio } from '../src/store'
import { MESSAGES } from '../src/i18n/prefs'

afterEach(cleanup)
// jsdom has no PointerEvent: a MouseEvent carries the coordinates.
if (!('PointerEvent' in globalThis)) (globalThis as { PointerEvent?: unknown }).PointerEvent = class extends MouseEvent {}

const TR = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const blurItem = { id: 'b1', type: 'blur' as const, start: 10, version: 2, duration: 30, region: { x: 100, y: 50, w: 400, h: 200 }, kind: 'blur' as const, strength: 20 }

describe('the track a new blur goes on', () => {
  const t = (id: string, kind: Track['kind'], busy = false, over: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items: busy ? [{ ...blurItem, id: `i-${id}` }] : [], ...over })
  const REGION = { x: 0, y: 0, w: 10, h: 10 }
  const place = (tracks: Track[]) => addBlurOps('q1', tracks, { start: 0, duration: 100 }, REGION, 'blur', 'Blur').ops

  it('passes over locked and hidden tracks', () => {
    const tracks = [t('v1', 'video', true), t('locked', 'video', false, { locked: true }), t('hidden', 'video', false, { muted: true }), t('free', 'video')]
    expect(blurTrack(tracks, 0, 100)).toBe('free')
    expect(blurTrack(tracks.slice(0, 3), 0, 100)).toBeNull()
  })

  it('a new one lies in front of every picture and behind the captions', () => {
    const tracks = [t('v1', 'video', true), t('v2', 'video', true), t('a1', 'audio'), t('c1', 'caption')]
    const [add, move, item] = place(tracks) as [Extract<Op, { op: 'addTrack' }>, Op, Op]
    expect(add).toEqual({ op: 'addTrack', sequence: 'q1', kind: 'video', name: 'Blur', id: add.id })
    expect(move).toEqual({ op: 'moveTrack', sequence: 'q1', track: add.id, index: 2 })
    expect(item).toMatchObject({ op: 'addItem', track: add.id })
    expect(place(tracks.slice(0, 2)).map((o) => o.op)).toEqual(['addTrack', 'addItem'])
  })
})

describe('hide tracks and blur areas in the studio', () => {
  const posts: { url: string; body: { ops?: Op[] } }[] = []
  let seqId = ''
  let ids: string[] = []
  const ops = () => posts.filter((p) => p.url === '/api/ops').map((p) => p.body.ops!)

  function setup(withBlur: boolean, muted = false) {
    posts.length = 0
    const p = createProject('T')
    seqId = p.sequence.id
    ids = p.sequence.tracks.map((t) => t.id)
    const tracks = p.sequence.tracks.map((t, i) =>
      i === 0 ? { ...t, items: [{ id: 'c1', type: 'clip', start: 0, version: 3, asset: 'a', in: 0, out: 100, volumeDb: 0, transform: TR }] } : i === 2 ? { ...t, muted } : t,
    )
    if (withBlur) tracks.push({ id: 'tb', kind: 'video', name: 'Blur', muted: false, items: [blurItem as never] })
    const seq = { ...p.sequence, tracks }
    const project = { ...p.project, assets: { a: { id: 'a', path: 'a.mp4', kind: 'video', durationFrames: 300, srcFps: 30, width: 1920, height: 1080, hasAudio: true, vfr: false, proxy: null, meta: {} } } }
    HTMLCanvasElement.prototype.getContext = (() => null) as never
    vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
      const u = String(url)
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
      if (init?.method === 'POST') {
        posts.push({ url: u, body: JSON.parse(init.body ?? '{}') })
        return ok({ rev: 1, touched: {} })
      }
      if (u === '/api/project') return ok({ dir: '/p', project, rev: 0 })
      if (u.startsWith('/api/sequence/')) return ok({ ...seq, rev: 0 })
      return ok({ jobs: [], comments: [], agents: [], entries: [], runs: [] })
    })
  }
  beforeEach(() => useStudio.setState({ lang: 'en', agentWork: { editing: [], stopped: null }, selection: [], playhead: 0 }))
  afterEach(() => vi.unstubAllGlobals())

  it('each track header has its switch: an eye on video and caption tracks, a speaker on audio tracks', async () => {
    setup(false, true)
    await useStudio.getState().load()
    render(<Timeline />)
    const hideV1 = screen.getByRole('button', { name: 'Hide track V1' })
    expect(hideV1.getAttribute('aria-pressed')).toBe('false')
    screen.getByRole('button', { name: 'Mute track A1' })
    const showCc = screen.getByRole('button', { name: 'Show track CC' })
    expect(showCc.getAttribute('aria-pressed')).toBe('true')
    fireEvent.click(hideV1)
    await waitFor(() => expect(ops()).toHaveLength(1))
    expect(ops()[0]).toEqual([{ op: 'setTrack', sequence: seqId, track: ids[0], patch: { muted: true } }])
    fireEvent.click(showCc)
    await waitFor(() => expect(ops()).toHaveLength(2))
    expect(ops()[1]).toEqual([{ op: 'setTrack', sequence: seqId, track: ids[2], patch: { muted: false } }])
  })

  it('the switches wait while an agent works', async () => {
    setup(false)
    await useStudio.getState().load()
    useStudio.setState({ agentWork: { editing: [{ actor: 'Claude', runId: 'r1', description: 'Cut', sinceSec: 1 }], stopped: null } })
    render(<Timeline />)
    expect((screen.getByRole('button', { name: 'Hide track V1' }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('Blur an area puts a blur item over the selected clip on a new track and selects it', async () => {
    setup(false)
    await useStudio.getState().load()
    useStudio.getState().setSelection(['c1'])
    render(<VfxPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Blur an area' }))
    await waitFor(() => expect(ops()).toHaveLength(1))
    const [addTrack, move, addItem] = ops()[0]! as [Extract<Op, { op: 'addTrack' }>, Op, Extract<Op, { op: 'addItem' }>]
    expect(addTrack).toMatchObject({ op: 'addTrack', sequence: seqId, kind: 'video', name: 'Blur' })
    // In front of the picture (V1), behind the captions.
    expect(move).toEqual({ op: 'moveTrack', sequence: seqId, track: addTrack.id, index: 1 })
    expect(addItem).toMatchObject({ op: 'addItem', sequence: seqId, track: addTrack.id, item: { type: 'blur', start: 0, duration: 100, region: { x: 720, y: 405, w: 480, h: 270 }, kind: 'blur', strength: 20 } })
    expect(useStudio.getState().selection).toEqual([(addItem.item as { id: string }).id])
  })

  it('Pixelate an area uses a free video track above the picture', async () => {
    setup(true)
    await useStudio.getState().load()
    useStudio.getState().setSelection(['c1'])
    render(<VfxPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Pixelate an area' }))
    await waitFor(() => expect(ops()).toHaveLength(1))
    // The Blur track has b1 over 10..40: busy over the clip's 0..100, so a new track goes on top.
    expect(ops()[0]!.map((o) => o.op)).toEqual(['addTrack', 'addItem'])
    expect((ops()[0]![1] as Extract<Op, { op: 'addItem' }>).item).toMatchObject({ kind: 'pixelate' })
  })

  it('with a blur item selected the inspector sets its kind and strength, and deletes it', async () => {
    setup(true)
    await useStudio.getState().load()
    useStudio.getState().setSelection(['b1'])
    render(<Inspector />)
    expect((screen.getByRole('radio', { name: 'Blur' }) as HTMLInputElement).checked).toBe(true)
    fireEvent.click(screen.getByRole('radio', { name: 'Pixelate' }))
    await waitFor(() => expect(ops()).toHaveLength(1))
    expect(ops()[0]).toEqual([{ op: 'setItem', sequence: seqId, item: 'b1', patch: { kind: 'pixelate' }, expect: 2 }])
    const slider = screen.getByRole('slider', { name: 'Strength' })
    fireEvent.change(slider, { target: { value: '40' } })
    fireEvent.pointerUp(slider)
    await waitFor(() => expect(ops()).toHaveLength(2))
    expect(ops()[1]![0]).toMatchObject({ op: 'setItem', item: 'b1', patch: { strength: 40 } })
    fireEvent.click(screen.getByRole('button', { name: 'Delete area' }))
    await waitFor(() => expect(ops()).toHaveLength(3))
    expect(ops()[2]![0]).toMatchObject({ op: 'deleteItem', item: 'b1' })
  })

  it('the box editor moves the selected blur rectangle with one edit and draws a new one elsewhere', async () => {
    setup(true)
    await useStudio.getState().load()
    useStudio.getState().setSelection(['b1'])
    useStudio.getState().setPlayhead(20)
    render(<BlurEditor />)
    const box = screen.getByTestId('blur-editor')
    // The stage is 960 x 540 on screen: half the project's 1920 x 1080.
    box.getBoundingClientRect = () => ({ left: 0, top: 0, width: 960, height: 540, right: 960, bottom: 540, x: 0, y: 0, toJSON: () => ({}) })
    const rect = screen.getByTestId('blur-rect')
    fireEvent.pointerDown(rect, { clientX: 100, clientY: 50, button: 0, pointerId: 1 })
    fireEvent.pointerMove(box, { clientX: 150, clientY: 70, pointerId: 1 })
    fireEvent.pointerUp(box, { clientX: 150, clientY: 70, pointerId: 1 })
    await waitFor(() => expect(ops()).toHaveLength(1))
    expect(ops()[0]).toEqual([{ op: 'setItem', sequence: seqId, item: 'b1', patch: { region: { x: 200, y: 90, w: 400, h: 200 } }, expect: 2 }])
    fireEvent.pointerDown(box, { clientX: 600, clientY: 300, button: 0, pointerId: 1 })
    fireEvent.pointerMove(box, { clientX: 700, clientY: 350, pointerId: 1 })
    fireEvent.pointerUp(box, { clientX: 700, clientY: 350, pointerId: 1 })
    await waitFor(() => expect(ops()).toHaveLength(2))
    expect(ops()[1]![0]).toMatchObject({ op: 'setItem', item: 'b1', patch: { region: { x: 1200, y: 600, w: 200, h: 100 } } })
  })

  it('blur items resolve to blur layers for the preview and are named on the timeline', async () => {
    setup(true)
    await useStudio.getState().load()
    const layers = layersAt(20)
    const b = layers.find((l) => l.type === 'blur')
    expect(b).toMatchObject({ type: 'blur', itemId: 'b1', effect: 'blur', strength: 20, bounds: { x: 100 / 1920, y: 50 / 1080, w: 400 / 1920, h: 200 / 1080 } })
    expect(itemLabel(blurItem as never, MESSAGES.en.timeline.blurKind)).toBe('Blur')
    expect(itemLabel({ ...blurItem, kind: 'pixelate' } as never, MESSAGES.ko.timeline.blurKind)).toBe('모자이크')
    expect(canDropOn(blurItem as never, 'video')).toBe(true)
    expect(canDropOn(blurItem as never, 'audio')).toBe(false)
    expect(canDropOn(blurItem as never, 'caption')).toBe(false)
  })
})
