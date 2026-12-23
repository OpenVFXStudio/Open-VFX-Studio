// What is dragged from the library over the timeline: where it would lie (timeline/incoming.ts), and that a drop lands
// there. One frame is one pixel; the clips on V1 end at 200, r is from 300 to 400.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, createEvent, fireEvent, render, screen } from '@testing-library/react'
import { createProject, type Asset, type ClipItem, type Op, type Sequence, type Track } from '@ovs/project'
import * as dropFiles from '../src/dropFiles'
import * as effects from '../src/effectAdd'
import { useStudio } from '../src/store'
import { carry, filesComing, landing } from '../src/timeline/incoming'
import { Timeline } from '../src/timeline/Timeline'

const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
const clip = (id: string, start: number, len: number): ClipItem => ({ id, type: 'clip', start, version: 1, asset: 'a', in: 0, out: len, volumeDb: 0, transform: T })
const track = (id: string, kind: Track['kind'], items: ClipItem[], o: Partial<Track> = {}): Track => ({ id, kind, name: id, muted: false, items, ...o })
const asset = (id: string, frames: number, kind: Asset['kind'] = 'video') => ({ id, path: `${id}.mp4`, kind, durationFrames: frames, srcFps: 30, width: 16, height: 9, hasAudio: true, vfr: false, proxy: null, meta: {} }) as unknown as Asset
const p = createProject('T')
const seq = { ...p.sequence, id: 's', tracks: [track('V1', 'video', [clip('p', 0, 200), clip('r', 300, 100)]), track('A1', 'audio', [])] } as Sequence
const aim = { fps: 30, points: [0, 200, 300, 400], within: 8 }
const lies = (l: ReturnType<typeof landing>) => l?.ghosts.map((g) => [g.fresh ? 'new' : g.track, g.start, g.end])

describe('where it would lie', () => {
  it('at the pointer, as long as it is', () => {
    const l = landing(seq, { assets: [asset('a', 60)] }, { ...aim, at: 230, track: 'V1' })
    expect(lies(l)).toEqual([['V1', 230, 290]])
    expect(l).toMatchObject({ at: 230, caught: null })
  })
  it('of a file with a marked part, only as long as that', () => {
    expect(lies(landing(seq, { assets: [{ ...asset('a', 60), marks: { in: 0.5, out: 1.5 } }] }, { ...aim, at: 230, track: 'V1' }))).toEqual([['V1', 230, 260]])
    // A part that is named, as a found line's, goes before the marks.
    expect(lies(landing(seq, { assets: [{ ...asset('a', 60), marks: { in: 0.5, out: 1.5 } }], part: { in: 0, out: 0.5 } }, { ...aim, at: 230, track: 'V1' }))).toEqual([['V1', 230, 245]])
  })
  it('its start catches, and so does its end; not when that is off', () => {
    expect(landing(seq, { assets: [asset('a', 60)] }, { ...aim, at: 205, track: 'V1' })).toMatchObject({ at: 200, caught: 200 })
    expect(landing(seq, { assets: [asset('a', 60)] }, { ...aim, at: 243, track: 'V1' })).toMatchObject({ at: 240, caught: 300 })
    expect(landing(seq, { assets: [asset('a', 60)] }, { ...aim, at: 243, track: 'V1', within: 0 })).toMatchObject({ at: 243, caught: null })
  })
  it('on others it goes to a free track, a new one when there is none', () => {
    expect(lies(landing(seq, { assets: [asset('a', 60)] }, { ...aim, at: 100, track: 'V1' }))).toEqual([['new', 100, 160]])
    expect(lies(landing(seq, { assets: [asset('m', 60, 'audio')] }, { ...aim, at: 100, track: 'V1' }))).toEqual([['A1', 100, 160]])
  })
  it('a part of a file is as long as that part', () => {
    const l = landing(seq, { assets: [asset('a', 60)], part: { in: 0.5, out: 1.5 } }, { ...aim, at: 230, track: 'V1' })
    expect(lies(l)).toEqual([['V1', 230, 260]])
    expect(l!.ghosts[0]!.item).toMatchObject({ in: 15, out: 45 })
  })
  it('several lie one after another; the end of the last catches', () => {
    const l = landing(seq, { assets: [asset('a', 30), asset('b', 40)] }, { ...aim, at: 226, track: 'V1' })
    expect(lies(l)).toEqual([['V1', 230, 260], ['V1', 260, 300]])
  })
  it('a text lies over the pictures', () => {
    expect(lies(landing(seq, { text: 'lower', frames: 120 }, { ...aim, at: 20, track: 'V1' }))).toEqual([['new', 20, 140]])
  })
  // The browser tells the types of files that are dragged in, not how long they are.
  const files = (...types: string[]) => filesComing({ types: ['Files'], items: types.map((type) => ({ kind: 'file', type })) } as unknown as DataTransfer)
  it('files from outside: a still as long as any; a video or a sound runs out into what is free', () => {
    expect(lies(landing(seq, files('image/png', 'image/jpeg')!, { ...aim, at: 400, track: 'V1' }))).toEqual([['V1', 400, 550], ['V1', 550, 700]])
    const l = landing(seq, files('video/mp4', 'video/mp4')!, { ...aim, at: 500, track: 'V1' })
    expect(lies(l)).toEqual([['V1', 500, 650]])
    expect(l!.ghosts[0]!.open).toBe(true)
    expect(lies(landing(seq, files('video/mp4')!, { ...aim, at: 230, track: 'V1' }))).toEqual([['V1', 230, 300]])
    expect(lies(landing(seq, files('audio/wav')!, { ...aim, at: 100, track: 'V1' }))).toEqual([['A1', 100, 250]])
    expect(lies(landing(seq, files('video/mp4')!, { ...aim, at: 100, track: 'V1' }))).toEqual([['new', 100, 250]])
  })
  it('only the start of such a one catches', () => {
    expect(landing(seq, files('video/mp4')!, { ...aim, at: 205, track: 'V1' })).toMatchObject({ at: 200, caught: 200 })
    expect(landing(seq, files('video/mp4')!, { ...aim, at: 296, track: 'V1', points: [297] })).toMatchObject({ at: 297 })
    expect(landing(seq, files('video/mp4')!, { ...aim, at: 245, track: 'V1', points: [246 + 150] })).toMatchObject({ at: 245, caught: null })
  })
  it('of a file whose kind is not told nothing is shown', () => {
    expect(files('')).toBeNull()
    expect(files('application/pdf')).toBeNull()
    expect(files('image/png', '')!).toMatchObject({ assets: [{ kind: 'image' }] })
  })
  it('a file that is gone lies nowhere', () => {
    expect(landing(seq, { assets: [{ ...asset('a', 60), missing: true }] }, { ...aim, at: 20 })).toBeNull()
  })
})

describe('the drop', () => {
  let applied: Op[][] = []
  const real = useStudio.getState().applyLocal
  beforeEach(() => {
    applied = []
    localStorage.clear()
    localStorage.setItem('ovs.timeline.rowSize', 's')
    vi.stubGlobal('fetch', async () => new Response('{}', { status: 200 }))
    useStudio.setState({ project: { ...p.project, fps: 30, assets: { a: asset('a', 60) } }, sequences: new Map([['s', seq]]), currentSequence: 's', selection: [], playhead: 0, snapping: true, range: null, lang: 'en', agentWork: { editing: [], stopped: null }, applyLocal: async (ops) => void applied.push(ops) })
  })
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
    vi.restoreAllMocks()
    useStudio.setState({ applyLocal: real })
  })
  // V1 is the first row under the ruler (26 px), 28 px high.
  const send = (type: 'dragOver' | 'drop', x: number, data: Record<string, string>, more: object = {}) => {
    const el = screen.getByTestId('timeline')
    const dataTransfer = { types: Object.keys(data), items: data.Files ? [{ kind: 'file', type: data.Files }] : [], files: data.Files ? [{ name: 'x' }] : [], getData: (t: string) => data[t] ?? '', dropEffect: 'none' }
    const e = createEvent[type](el, { dataTransfer, ...more })
    Object.defineProperties(e, { clientX: { value: x }, clientY: { value: 40 }, ...('altKey' in more ? { altKey: { value: true } } : {}) })
    act(() => void fireEvent(el, e))
    return dataTransfer
  }
  const A = { 'application/x-ovs-asset': 'a' }
  it('lands where it was shown: on the cut, or with Alt under the pointer', () => {
    render(<Timeline />)
    carry({ kind: 'assets', ids: ['a'] })
    expect(send('dragOver', 205, A).dropEffect).toBe('copy')
    send('drop', 205, A)
    send('drop', 205, A, { altKey: true })
    expect(applied.map((o) => (o.at(-1) as { item: { start: number } }).item.start)).toEqual([200, 205])
  })
  it('with Alt over a clip it goes in that clip, where the clip can have it', () => {
    const songs = { a: asset('a', 60), long: asset('long', 900), song: asset('song', 900, 'audio') }
    useStudio.setState({ project: { ...useStudio.getState().project!, assets: songs } })
    render(<Timeline />)
    const over = (id: string) => ({ 'application/x-ovs-asset': id })
    carry({ kind: 'assets', ids: ['long'] })
    expect(send('dragOver', 100, over('long'), { altKey: true }).dropEffect).toBe('copy')
    send('drop', 100, over('long'), { altKey: true })
    expect(applied.at(-1)).toEqual([{ op: 'setItem', sequence: 's', item: 'p', patch: { asset: 'long', in: 0, out: 200 }, expect: 1 }])
    expect(useStudio.getState().selection).toEqual(['p'])
    // A sound can not: it lands under the pointer. So does a file let go without Alt.
    carry({ kind: 'assets', ids: ['song'] })
    send('drop', 100, over('song'), { altKey: true })
    carry({ kind: 'assets', ids: ['long'] })
    send('drop', 100, over('long'))
    expect(applied.slice(1).map((o) => o.at(-1)!.op)).toEqual(['addItem', 'addItem'])
    expect((applied[1]!.at(-1) as { item: { start: number } }).item.start).toBe(100)
  })
  it('an effect goes on the clip it is let go on, and nowhere else', () => {
    const add = vi.spyOn(effects, 'addEffectToSelected').mockResolvedValue()
    render(<Timeline />)
    const E = { 'application/x-ovs-effect': 'shake' }
    carry({ kind: 'effect', title: 'Shake', use: 'shake' })
    expect(send('dragOver', 250, E).dropEffect).toBe('none')
    expect(send('dragOver', 350, E).dropEffect).toBe('copy')
    send('drop', 350, E)
    expect(useStudio.getState().selection).toEqual(['r'])
    expect(add).toHaveBeenCalledWith('shake')
  })
  it('a file from outside lands where it was shown; with Alt, or when its kind is not told, under the pointer', () => {
    const put = vi.spyOn(dropFiles, 'importDropped').mockResolvedValue()
    render(<Timeline />)
    expect(send('dragOver', 205, { Files: 'video/mp4' }).dropEffect).toBe('copy')
    send('drop', 205, { Files: 'video/mp4' })
    send('drop', 205, { Files: 'video/mp4' }, { altKey: true })
    send('drop', 205, { Files: 'application/x-unknown' })
    expect(put.mock.calls.map((c) => c[1])).toEqual([200, 205, 205].map((at) => ({ at, track: 'V1' })))
  })
  it('nothing can be let go while an agent works', () => {
    useStudio.setState({ agentWork: { editing: ['x'], stopped: null } as never })
    render(<Timeline />)
    carry({ kind: 'assets', ids: ['a'] })
    expect(send('dragOver', 205, A).dropEffect).toBe('none')
    expect(send('dragOver', 205, { Files: 'video/mp4' }).dropEffect).toBe('none')
  })
})
