// The preview's transitions (preview/CutStage.tsx, player.ts): what each side shows, and that a layer keeps its element
// when it goes into a transition and comes out of it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, render, waitFor } from '@testing-library/react'
import { createProject, DEFAULT_TRANSFORM, type Asset, type ClipItem, type Item, type Project, type SceneItem, type Sequence } from '@ovs/project'
import { cutLook, rampGain } from '@ovs/project/cuts'
import { withSpeed } from '@ovs/project/timemap'
import { cutGroups, sideStyle } from '../src/preview/CutStage'
import { effectStandby, layersAt, mediaTiming, sceneStandby, speedRequest, type LayerSource, type PlayerLayer } from '../src/preview/player'
import { Preview, resetSpeedMedia } from '../src/preview/Preview'
import { useStudio } from '../src/store'

const clip = (id: string, start: number, from: number, out: number, over: Partial<ClipItem> = {}): ClipItem => ({ type: 'clip', id, start, version: 1, asset: 'v', in: from, out, volumeDb: 0, transform: { ...DEFAULT_TRANSFORM }, ...over })
const scene = (id: string, start: number, duration: number, over: Partial<SceneItem> = {}): SceneItem => ({ type: 'scene', id, start, version: 1, duration, src: `scenes/${id}.html`, props: {}, transform: { ...DEFAULT_TRANSFORM }, ...over })
const to = (id: string, length: number, over: object = {}) => ({ transition: { to: id, kind: 'dissolve', length, ...over } })

function world(items: Item[], frames = 100): LayerSource & { project: Project; seq: Sequence } {
  const made = createProject('t', { fps: 30, width: 640, height: 360 })
  const asset: Asset = { id: 'v', path: 'media/v.mp4', kind: 'video', durationFrames: frames, srcFps: 30, width: 640, height: 360, hasAudio: true, vfr: false, meta: {} } as Asset
  const project = { ...made.project, assets: { v: asset } }
  const seq = { ...made.sequence, id: 'q1' }
  seq.tracks = seq.tracks.map((t, i) => (i === 0 ? { ...t, items } : t))
  return { project, sequences: new Map([[seq.id, seq]]), currentSequence: seq.id, seq }
}
const video = (l: PlayerLayer | undefined) => {
  if (l?.type !== 'video') throw new Error('not a video')
  return l
}

describe('layers in a transition', () => {
  it('shows both clips, each a side, with the sound of each along the crossfade', () => {
    const src = world([clip('a', 0, 0, 40, to('b', 20)), clip('b', 40, 30, 80)])
    expect(layersAt(29, src).map((l) => [l.itemId, l.cut?.side])).toEqual([['a', undefined]])
    const both = layersAt(35, src)
    expect(both.map((l) => [l.type, l.itemId, l.cut?.side])).toEqual([['video', 'a', 'from'], ['video', 'b', 'to']])
    const [a, b] = both.map(video)
    expect(a!.mediaSec).toBeCloseTo(35 / 30)
    expect(b!.mediaSec).toBeCloseTo(25 / 30)
    expect(a!.volume).toBeCloseTo(rampGain([{ start: 30, end: 50, dir: 'out', cross: true }], 35))
    expect(b!.volume).toBeCloseTo(rampGain([{ start: 30, end: 50, dir: 'in', cross: true }], 35))
    expect(a!.silent).toBeUndefined()
    expect(layersAt(50, src).map((l) => [l.itemId, l.cut?.side])).toEqual([['b', undefined]])
  })

  it('a fade of one frame is heard as half of that frame, not as a hole', () => {
    const src = world([clip('a', 0, 0, 40, { soundFadeOut: 1 }), clip('b', 40, 50, 80, { soundFadeIn: 1 })])
    expect([38, 39, 40, 41].map((f) => video(layersAt(f, src)[0]).volume)).toEqual([1, 0.5, 0.5, 1])
  })

  it('stands still past its footage, and its sound has ended there', () => {
    const src = world([clip('a', 0, 60, 98, to('b', 20)), clip('b', 38, 4, 80)])
    const a = video(layersAt(41, src).find((l) => l.itemId === 'a'))
    expect(a).toMatchObject({ held: true, silent: true })
    expect(a.mediaSec).toBeCloseTo(99 / 30)
    expect(mediaTiming(a, 'asset', 30).stepped).toBe(true)
    const b = video(layersAt(28, src).find((l) => l.itemId === 'b'))
    expect(b).toMatchObject({ held: true })
    expect(b.mediaSec).toBe(0)
    const later = video(layersAt(35, src).find((l) => l.itemId === 'b'))
    expect(later.held).toBeUndefined()
    expect(mediaTiming(later, 'asset', 30).stepped).toBe(false)
  })

  it('cuts the sound hard when it does not cross', () => {
    const src = world([clip('a', 0, 0, 40, to('b', 20, { sound: false })), clip('b', 40, 30, 80)])
    const at = (f: number) => layersAt(f, src).map(video).map((l) => [l.itemId, l.volume, !!l.silent])
    expect(at(39)).toEqual([['a', 1, false], ['b', 1, true]])
    expect(at(40)).toEqual([['a', 1, true], ['b', 1, false]])
  })

  it('asks for the reversed file and the speed sound with what plays past the edges', () => {
    const a = clip('a', 0, 0, 40, to('b', 20))
    const b = withSpeed(clip('b', 40, 30, 80), -1, null)
    const src = world([a, b])
    const layers = layersAt(35, src)
    const l = video(layers.find((x) => x.itemId === 'b'))
    expect(speedRequest(l)).toContain('in=30&out=90')
    // Ten frames before its start, backwards: past its out.
    expect(l.speed!.sourceSec).toBeCloseTo(84 / 30)
    expect(l.mediaSec).toBeCloseTo((89 - 84) / 30)
    const sound = layers.find((x) => x.type === 'audio' && x.itemId === 'b')!
    expect(speedRequest(sound)).toContain('&cut=-10&duration=60&in=30&out=90')
    expect(sound.type === 'audio' && sound.mediaSec).toBeCloseTo(5 / 30)
  })

  it('a scene holds its first and its last frame', () => {
    const src = world([scene('a', 0, 40, to('b', 20)), scene('b', 40, 40)])
    const frames = (f: number) => layersAt(f, src).map((l) => (l.type === 'scene' ? l.sceneFrame : null))
    expect(frames(35)).toEqual([35, 0])
    expect(frames(45)).toEqual([39, 5])
  })

  it('keeps one page waiting for a scene that shows in more than one layer', () => {
    const src = world([scene('a', 0, 40, to('b', 20)), scene('b', 40, 40)])
    expect(sceneStandby(10, src).map((l) => l.itemId)).toEqual(['b'])
    expect(sceneStandby(35, src)).toEqual([])
    expect(effectStandby(35, src)).toEqual([])
  })

  it('a fade is in the opacity and the volume', () => {
    const src = world([clip('a', 0, 0, 40, { fadeIn: 10, fadeOut: 20 })])
    const at = (f: number) => video(layersAt(f, src)[0])
    expect(at(0).values.opacity).toBe(0)
    expect(at(5).values.opacity).toBeCloseTo(0.5)
    expect(at(5).volume).toBeCloseTo(0.5)
    expect(at(15).values.opacity).toBe(1)
    expect(at(30).volume).toBeCloseTo(0.5)
  })
})

describe('cutGroups', () => {
  it('puts the two sides together, and apart when they blend in different ways', () => {
    const screen = { transform: { ...DEFAULT_TRANSFORM, blend: 'screen' as const } }
    const groups = (a: object, b: object) => {
      const src = world([clip('a', 0, 0, 40, { ...to('b', 20), ...a }), clip('b', 40, 30, 80, b)])
      const layers = layersAt(35, src)
      const g = cutGroups(layers, 35)
      expect(layers.every((l) => l.blend === undefined)).toBe(true)
      return { blends: g.groups.map((x) => x.blend), sides: layers.map((l) => g.sideOf.get(l)!.side), one: new Set([...g.sideOf.values()].map((s) => s.group)).size }
    }
    expect(groups({}, {})).toEqual({ blends: ['normal'], sides: ['from', 'to'], one: 1 })
    expect(groups(screen, screen)).toEqual({ blends: ['screen'], sides: ['from', 'to'], one: 1 })
    expect(groups(screen, {})).toEqual({ blends: ['screen', 'normal'], sides: ['from', 'to'], one: 2 })
  })

  it('shows each side as the look says', () => {
    expect(sideStyle(cutLook('dissolve', undefined, 0.25), 'from')).toEqual({ opacity: 0.75 })
    expect(sideStyle(cutLook('dissolve', undefined, 0.25), 'to')).toEqual({ opacity: 0.25 })
    expect(sideStyle(cutLook('push', { direction: 'left' }, 0.5), 'from')).toEqual({ transform: 'translateX(-50%)' })
    expect(sideStyle(cutLook('push', { direction: 'left' }, 0.5), 'to')).toEqual({ transform: 'translateX(50%)' })
    expect(sideStyle(cutLook('push', { direction: 'down' }, 0.5), 'to')).toEqual({ transform: 'translateY(-50%)' })
    expect(sideStyle(cutLook('wipe', { direction: 'up-left', softness: 50 }, 0.5), 'to')).toEqual({ maskImage: 'linear-gradient(to top left, #000 25%, transparent 75%)' })
    expect(sideStyle(cutLook('wipe', { direction: 'right' }, 0.25), 'from')).toEqual({ maskImage: 'linear-gradient(to right, transparent 25%, #000 25%)' })
  })
})

describe('a transition page', () => {
  const page = { kind: 'effects/ink.html', settings: { tint: '#ff0000' } }
  it('runs on each picture while it plays, told its side and how far it is', () => {
    const src = world([clip('a', 0, 0, 40, to('b', 20, page)), clip('b', 40, 30, 80)])
    expect(video(layersAt(20, src)[0]).pages).toBeUndefined()
    const [a, b] = layersAt(35, src).map(video)
    expect(a!.pages!.map((p) => p.effect)).toEqual(['effects/ink.html'])
    expect(a!.pageProps).toEqual([{ tint: '#ff0000', progress: 0.275, side: 'from' }])
    expect(b!.pageProps).toEqual([{ tint: '#ff0000', progress: 0.275, side: 'to' }])
    // Frames count from each clip's first frame, which the second picture has not reached yet.
    expect([a!.clipFrame, b!.clipFrame]).toEqual([35, -5])
    expect(cutGroups(layersAt(35, src), 35).groups[0]!.look).toEqual({ how: 'over' })
    expect(sideStyle({ how: 'over' }, 'to')).toEqual({ mixBlendMode: 'normal' })
    expect(sideStyle({ how: 'over' }, 'from')).toEqual({})
  })
  it('is made ready for both clips before it starts, the one on screen too', () => {
    const src = world([clip('a', 0, 0, 40, to('b', 20, page)), clip('b', 40, 30, 80)])
    expect(effectStandby(20, src).map((l) => l.itemId).sort()).toEqual(['a', 'b'])
    expect(effectStandby(35, src)).toEqual([])
  })
})

describe('the stage', () => {
  beforeEach(() => {
    vi.stubGlobal('fetch', async (url: string) => new Response(JSON.stringify(String(url) === '/api/session' ? { mediaToken: 'tok' } : { jobs: [], comments: [], history: { entries: [], runs: [] }, agents: [] }), { status: 200 }))
    HTMLMediaElement.prototype.pause = () => undefined
    HTMLMediaElement.prototype.play = async () => undefined
    resetSpeedMedia()
  })
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
  })

  it('the second picture of a transition page dissolves in until its page has drawn it', async () => {
    const src = world([clip('a', 0, 0, 40, to('b', 20, { kind: 'effects/ink.html' })), clip('b', 40, 30, 80)])
    useStudio.setState({ ...src, playhead: 34, comments: [], selection: [] })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('.cut-side video')).toHaveLength(2))
    const box = (side: string) => container.querySelector<HTMLElement>(`.cut-side[data-side="${side}"] [style*="opacity"]`)!
    expect(Number(box('to').style.opacity)).toBeCloseTo(0.225)
    expect(Number(box('from').style.opacity)).toBe(1)
  })

  it('moves a layer into the transition and out again in the same element', async () => {
    const src = world([scene('a', 0, 40, to('b', 20)), scene('b', 40, 40)])
    useStudio.setState({ ...src, playhead: 10, comments: [], selection: [] })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('iframe')).toHaveLength(2))
    const page = (id: string) => container.querySelector(`[data-testid="scene-${id}"] iframe`)!
    const [a, b] = [page('a'), page('b')]
    const side = (el: Element) => el.closest('.cut-side')?.getAttribute('data-side')
    expect([side(a), side(b)]).toEqual([undefined, undefined])
    act(() => useStudio.getState().setPlayhead(35))
    expect(page('a')).toBe(a)
    expect(page('b')).toBe(b)
    expect([side(a), side(b)]).toEqual(['from', 'to'])
    const group = a.closest<HTMLElement>('.cut-group')!
    expect(group).toBe(b.closest('.cut-group'))
    expect(group.hidden).toBe(false)
    act(() => useStudio.getState().setPlayhead(55))
    expect(page('b')).toBe(b)
    expect(side(b)).toBeUndefined()
    expect(group.hidden).toBe(true)
  })
})
