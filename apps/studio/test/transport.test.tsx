// Playing a range, and looping: where the transport goes (preview/transport.ts), and what the preview's media does when
// the loop starts again (Preview.tsx).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { Preview, resetSpeedMedia } from '../src/preview/Preview'
import { advance, hands, nearLoop, playFrom, startWaiting, swapTwins, useTwins, type Hand } from '../src/preview/transport'
import { useStudio } from '../src/store'
import { TimeCode } from '../src/timeline/Playhead'
import { buildFixture } from './fixtures'

const all = { from: 0, to: 400 }
const part = { from: 50, to: 120 }

describe('where playback goes', () => {
  it('runs on, and stops on the last frame of what plays', () => {
    expect(advance(10, 2.5, all, 400, false)).toEqual({ pos: 12.5 })
    expect(advance(399, 1.2, all, 400, false)).toEqual({ pos: 399, stop: true })
    expect(advance(119.5, 1, part, 400, false)).toEqual({ pos: 119, stop: true })
  })

  it('looping, it goes on from the in point with the time it ran over, so the loop keeps its length', () => {
    const r = advance(119.5, 1.25, part, 400, true)
    expect(r.wrapped).toBe(true)
    expect(r.pos).toBeCloseTo(50.75)
    expect(advance(399.5, 1, all, 400, true)).toEqual({ pos: 0.5, wrapped: true })
    // A long pause between two frames (a hidden window) is still inside the loop.
    expect(advance(60, 70 * 10 + 5, part, 400, true).pos).toBeCloseTo(65)
  })

  it('past the out point (the user went there) it plays to the end of the video, and loops from the in point', () => {
    expect(advance(200, 1, part, 400, false)).toEqual({ pos: 201 })
    expect(advance(399.5, 1, part, 400, false)).toEqual({ pos: 399, stop: true })
    expect(advance(399.5, 1, part, 400, true).pos).toBeCloseTo(50.5)
  })

  it('backwards it stops at the in point, or loops from the out point; from the in point on it goes back further', () => {
    expect(advance(50.5, -1, part, 400, false)).toEqual({ pos: 50, stop: true })
    expect(advance(50.5, -1, part, 400, true)).toEqual({ pos: 119.5, wrapped: true })
    expect(advance(50, -1, part, 400, false)).toEqual({ pos: 49 })
    expect(advance(0.5, -1, all, 400, false)).toEqual({ pos: 0, stop: true })
    // Exactly on the in point: the last frame of the loop, never the frame after it.
    expect(Math.floor(advance(51, -1, part, 400, true).pos)).toBe(119)
  })

  it('an empty timeline plays on', () => {
    expect(advance(10, 1, { from: 0, to: 0 }, 0, true)).toEqual({ pos: 11 })
  })

  it('Play starts at the in point when the playhead is outside the range or on its last frame', () => {
    expect(playFrom(10, part)).toBe(50)
    expect(playFrom(300, part)).toBe(50)
    expect(playFrom(119, part)).toBe(50)
    expect(playFrom(80, part)).toBe(80)
    expect(playFrom(399, all)).toBe(0)
    expect(playFrom(10, { from: 0, to: 0 })).toBe(10)
  })

  it('what waits is started a little ahead, once, and is put back when the loop does not come', () => {
    vi.useFakeTimers()
    const said: string[] = []
    const hand = (item: string, parked: boolean): Hand => ({ item, parked, start: (r) => void said.push(`${item} ${parked ? 'waiting' : 'shown'} start ${r}`), stop: () => void said.push(`${item} ${parked ? 'waiting' : 'shown'} stop`) })
    const all = [hand('a', false), hand('a', true), hand('b', false)]
    all.forEach((h) => hands.add(h))
    try {
      const early = startWaiting(() => ['a'], 2, 0.02)
      vi.advanceTimersByTime(19)
      expect(said).toEqual([])
      vi.advanceTimersByTime(2)
      expect(said).toEqual(['a waiting start 2'])
      early(false)
      expect(said).toHaveLength(1)
      early(true)
      expect(said.splice(0)).toEqual(['a waiting start 2', 'a waiting stop'])
      startWaiting(() => ['a'], 1, 0.02)(true)
      vi.advanceTimersByTime(100)
      expect(said.splice(0)).toEqual(['a waiting stop'])
      // The loop starts again: the new sound before the old one goes. An item that does not wait is left alone.
      swapTwins(['a'], 1)
      expect(said).toEqual(['a waiting start 1', 'a shown stop'])
    } finally {
      all.forEach((h) => hands.delete(h))
      useTwins.setState({ second: {} })
      vi.useRealTimers()
    }
  })

  it('the loop start is made ready in the last seconds before it, sooner when playing faster', () => {
    const far = { from: 0, to: 3000 }
    expect(nearLoop(2000, 1, far, 3000, 30)).toBe(false)
    expect(nearLoop(2900, 1, far, 3000, 30)).toBe(true)
    expect(nearLoop(2000, 8, far, 3000, 30)).toBe(false)
    expect(nearLoop(2300, 8, far, 3000, 30)).toBe(true)
    expect(nearLoop(2900, -1, far, 3000, 30)).toBe(false)
    // Past the out point, the end of the video is where it goes back.
    expect(nearLoop(130, 1, part, 3000, 30)).toBe(false)
  })
})

describe('the preview, playing a range', () => {
  let frames: FrameRequestCallback[] = []
  let now = 0
  /** One animation frame, `ms` after the last. */
  const tick = (ms: number) =>
    act(() => {
      now += ms
      const due = frames
      frames = []
      for (const f of due) f(now)
    })
  const playhead = () => useStudio.getState().playhead
  const playButton = () => screen.getByTestId('btn-play')
  beforeEach(() => {
    frames = []
    now = 1000
    const fx = buildFixture()
    useTwins.setState({ second: {} })
    useStudio.setState({ project: fx.project, sequences: fx.sequences, currentSequence: fx.seqId, playhead: 0, comments: [], selection: [], controlEdit: null, loop: false })
    useStudio.setState({ range: { in: 20, out: 80 } })
    vi.stubGlobal('fetch', async (url: string) => new Response(JSON.stringify(String(url) === '/api/session' ? { mediaToken: 't' } : { jobs: [], comments: [] }), { status: 200 }))
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb))
    vi.stubGlobal('cancelAnimationFrame', () => undefined)
    vi.spyOn(performance, 'now').mockImplementation(() => now)
    // jsdom's media elements do not run: they only remember whether they play.
    Object.defineProperty(HTMLMediaElement.prototype, 'paused', { configurable: true, get(this: { on?: boolean }) { return !this.on } })
    HTMLMediaElement.prototype.play = async function (this: { on?: boolean }) { this.on = true }
    HTMLMediaElement.prototype.pause = function (this: { on?: boolean }) { this.on = false }
    resetSpeedMedia()
  })
  afterEach(() => {
    cleanup()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
    delete (HTMLMediaElement.prototype as { paused?: boolean }).paused
    useStudio.setState({ range: null, loop: false })
  })

  it('Play goes to the in point, stops on the last frame of the range, and says it is playing meanwhile', async () => {
    render(<Preview />)
    fireEvent.click(playButton())
    expect(playhead()).toBe(20)
    expect(useStudio.getState().playing).toBe(true)
    tick(1000)
    expect(playhead()).toBe(50)
    tick(1100)
    expect(playhead()).toBe(79)
    expect(playButton().getAttribute('aria-label')).toBe('Play')
    expect(useStudio.getState().playing).toBe(false)
  })

  it('the time under the picture is written as the one over the tracks', () => {
    useStudio.setState({ range: null, playhead: 77 })
    render(<><Preview /><TimeCode fps={30} /></>)
    expect(screen.getByTestId('timeline-timecode').textContent).toBe('00:00:02:17')
    expect(screen.getByTestId('timecode').textContent).toBe('00:00:02:17')
    expect(screen.getByTestId('timecode').nextElementSibling!.textContent).toMatch(/^\/ \d\d:\d\d:\d\d:\d\d$/)
  })

  it('a loop button in the playback bar, which also loops the whole video', () => {
    useStudio.setState({ range: null, playhead: 390 })
    render(<Preview />)
    const loop = screen.getByRole('button', { name: 'Loop the whole video' })
    expect(loop.getAttribute('aria-pressed')).toBe('false')
    fireEvent.click(loop)
    expect(loop.getAttribute('aria-pressed')).toBe('true')
    fireEvent.click(playButton())
    tick(500)
    expect(playhead()).toBe(5)
    expect(playButton().getAttribute('aria-label')).toBe('Pause')
  })

  it('a second element waits, silent, at the in point and takes over when the loop starts again; the first one stops', async () => {
    useStudio.setState({ loop: true, playhead: 20 })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(1))
    const first = container.querySelector('video')!
    fireEvent.click(playButton())
    tick(100)
    const both = [...container.querySelectorAll('video')]
    expect(both).toHaveLength(2)
    const waiting = both.find((v) => v !== first)!
    expect([first.paused, first.muted]).toEqual([false, false])
    expect([waiting.paused, waiting.muted]).toEqual([true, true])
    expect(waiting.currentTime).toBeCloseTo(20 / 30, 3)
    expect(waiting.closest('[data-parked]')).toBeTruthy()
    first.currentTime = 79 / 30
    tick(1950)
    expect(playhead()).toBe(21)
    // The waiting one plays on without a seek; the old one is silent and back at the in point.
    expect([waiting.paused, waiting.muted]).toEqual([false, false])
    expect(waiting.currentTime).toBeCloseTo(20 / 30, 3)
    expect(waiting.closest('[data-parked]')).toBeNull()
    expect([first.paused, first.muted]).toEqual([true, true])
    expect(first.currentTime).toBeCloseTo(20 / 30, 3)
    expect([...container.querySelectorAll('video')]).toEqual(expect.arrayContaining([first, waiting]))
    // And round again, the other way.
    waiting.currentTime = 79 / 30
    tick(2000)
    expect([first.paused, waiting.paused]).toEqual([false, true])
  })

  describe('with the window hidden, where no animation frame comes', () => {
    /** The worker whose clock runs then (preview/ticker.ts). */
    let workers: { onmessage: (() => void) | null; ended: boolean }[] = []
    const show = (state: 'hidden' | 'visible') => {
      vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(state)
      act(() => void document.dispatchEvent(new Event('visibilitychange')))
    }
    const beat = (ms: number) =>
      act(() => {
        now += ms
        for (const w of workers) if (!w.ended) w.onmessage?.()
      })
    beforeEach(() => {
      workers = []
      vi.stubGlobal('Worker', class {
        onmessage: (() => void) | null = null
        ended = false
        constructor() { workers.push(this) }
        terminate() { this.ended = true }
      })
      vi.stubGlobal('URL', Object.assign(URL, { createObjectURL: () => 'blob:x', revokeObjectURL: () => undefined }))
    })

    it('playback goes on, ends on the last frame of the range, and its sound with it', async () => {
      useStudio.setState({ playhead: 20 })
      const { container } = render(<Preview />)
      await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(1))
      fireEvent.click(playButton())
      tick(100)
      expect(workers).toHaveLength(0)
      show('hidden')
      // A frame that was asked for before must not count too.
      frames = []
      beat(1000)
      expect(playhead()).toBe(53)
      beat(1000)
      expect(playhead()).toBe(79)
      expect(useStudio.getState().playing).toBe(false)
      expect(container.querySelector('video')!.paused).toBe(true)
      expect(workers.map((w) => w.ended)).toEqual([true])
    })

    it('it loops there, the waiting element started on the beat before; back in sight the frames take over', async () => {
      useStudio.setState({ loop: true, playhead: 20 })
      const { container } = render(<Preview />)
      await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(1))
      const first = container.querySelector('video')!
      fireEvent.click(playButton())
      tick(100)
      const waiting = [...container.querySelectorAll('video')].find((v) => v !== first)!
      show('hidden')
      frames = []
      beat(1870)
      // 30 ms before the loop starts again: its timer would come up to a second late here.
      expect([first.paused, waiting.paused]).toEqual([false, false])
      expect(playhead()).toBe(79)
      beat(60)
      expect(playhead()).toBe(20)
      expect([first.paused, waiting.paused]).toEqual([true, false])
      show('visible')
      expect(workers.map((w) => w.ended)).toEqual([true])
      tick(500)
      expect(playhead()).toBe(35)
    })
  })

  describe('at a plain cut', () => {
    const T = { x: 0, y: 0, scale: 1, rotation: 0, opacity: 1 }
    const clip = (id: string, asset: string, start: number, from: number, len: number, more = {}) => ({ id, type: 'clip', start, version: 1, asset, in: from, out: from + len, volumeDb: 0, transform: T, ...more })
    /** V1: one 0-60, two 60-120, three 120-180. A1: a sound from 60 on. */
    const cuts = (at: number, more: { muted?: boolean } = {}) => {
      const fx = buildFixture()
      const seq = fx.sequences.get(fx.seqId)!
      const track = (id: string, kind: string, items: unknown[], o = {}) => ({ id, kind, name: id, muted: false, items, ...o })
      const tracks = [track('v1', 'video', [clip('one', 'a', 0, 0, 60), clip('two', 'b', 60, 90, 60), clip('three', 'a', 120, 300, 60)]), track('a1', 'audio', [clip('wind', 'w', 60, 15, 120)], more)]
      const w = { ...fx.project.assets.a!, id: 'w', path: 'w.wav', kind: 'audio' }
      useStudio.setState({ project: { ...fx.project, assets: { ...fx.project.assets, w } }, sequences: new Map([[seq.id, { ...seq, tracks }]]), currentSequence: seq.id, playhead: at, range: null } as never)
      return render(<Preview />).container
    }
    const parked = (box: HTMLElement) => [...box.querySelectorAll<HTMLMediaElement>('video, audio')].filter((e) => e.tagName === 'AUDIO' ? e.muted : e.closest('[data-parked]'))
    const shown = (box: HTMLElement) => box.querySelector<HTMLVideoElement>('[data-item] video')!

    it('the next clip and the next sound wait on their first frame, start a little before it and go on there without a seek; the old clip lets go of its file', async () => {
      const load = vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(() => undefined)
      const box = cuts(10)
      await waitFor(() => expect(shown(box)).toBeTruthy())
      const one = shown(box)
      fireEvent.click(playButton())
      tick(100)
      expect(parked(box).map((e) => [e.tagName, e.paused, e.muted])).toEqual([['VIDEO', true, true], ['AUDIO', true, true]])
      const [two, wind] = parked(box) as [HTMLMediaElement, HTMLMediaElement]
      expect([two.currentTime, wind.currentTime].map((t) => Math.round(t * 30))).toEqual([90, 15])
      expect((two.closest('[data-parked]') as HTMLElement).style.visibility).toBe('hidden')
      // 20 ms before the cut.
      tick(1547)
      expect(playhead()).toBe(59)
      expect([two.paused, wind.paused, one.paused]).toEqual([false, false, false])
      const seeks = vi.fn()
      for (const e of [two, wind]) e.addEventListener('seeking', seeks)
      const before = [two.currentTime, wind.currentTime]
      tick(30)
      expect(playhead()).toBe(60)
      expect(shown(box)).toBe(two)
      expect([two.paused, two.muted, wind.paused, wind.muted]).toEqual([false, false, false, false])
      expect([two.currentTime, wind.currentTime]).toEqual(before)
      expect(box.contains(one)).toBe(false)
      expect([one.hasAttribute('src'), load.mock.contexts.includes(one)]).toEqual([false, true])
    })

    it('one after the other: never more than the timeline needs, none backwards, none of a muted track', async () => {
      const box = cuts(10, { muted: true })
      await waitFor(() => expect(shown(box)).toBeTruthy())
      fireEvent.click(playButton())
      tick(100)
      expect(parked(box)).toHaveLength(1)
      tick(1000)
      expect(parked(box)).toHaveLength(1)
      // At twice the speed two seconds reach further.
      fireEvent.keyDown(screen.getByTestId('preview'), { key: 'l' })
      expect(parked(box)).toHaveLength(2)
      fireEvent.keyDown(screen.getByTestId('preview'), { key: 'j' })
      expect(parked(box)).toHaveLength(0)
    })

    it('a jump away before the cut stops what had started; a pause keeps it waiting', async () => {
      const box = cuts(10)
      await waitFor(() => expect(shown(box)).toBeTruthy())
      fireEvent.click(playButton())
      tick(1647)
      const two = parked(box)[0]!
      expect(two.paused).toBe(false)
      fireEvent.click(playButton())
      expect([two.paused, two.muted, box.contains(two)]).toEqual([true, true, true])
      act(() => useStudio.getState().setPlayhead(170))
      expect(box.contains(two)).toBe(false)
    })

    it('paused, once the playhead rests: a step over the cut shows the clip that waited', async () => {
      const box = cuts(59)
      await waitFor(() => expect(parked(box)).toHaveLength(2))
      const two = parked(box)[0]!
      act(() => useStudio.getState().setPlayhead(60))
      expect(shown(box)).toBe(two)
    })

    it('nothing waits past the end of a range that plays', async () => {
      const box = cuts(10)
      act(() => useStudio.setState({ range: { in: 0, out: 60 } }))
      await waitFor(() => expect(shown(box)).toBeTruthy())
      fireEvent.click(playButton())
      tick(1000)
      expect(parked(box)).toHaveLength(0)
    })
  })

  it('nothing waits while it does not loop, or is paused', async () => {
    useStudio.setState({ playhead: 20 })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(1))
    fireEvent.click(playButton())
    tick(100)
    expect(container.querySelectorAll('video')).toHaveLength(1)
    act(() => useStudio.setState({ loop: true }))
    expect(container.querySelectorAll('video')).toHaveLength(2)
    fireEvent.click(playButton())
    expect(container.querySelectorAll('video')).toHaveLength(1)
  })

  it('a scene at the in point waits too, loaded and hidden', async () => {
    useStudio.setState({ range: { in: 60, out: 120 }, loop: true, playhead: 60 })
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('iframe')).toHaveLength(1))
    const first = container.querySelector('iframe')!
    fireEvent.click(playButton())
    tick(100)
    const frames2 = [...container.querySelectorAll('iframe')]
    expect(frames2).toHaveLength(2)
    const waiting = frames2.find((f) => f !== first)!
    const hidden = (f: HTMLIFrameElement) => (f.closest('[data-testid^=scene-]') as HTMLElement).style.visibility === 'hidden'
    expect([hidden(first), hidden(waiting)]).toEqual([false, true])
    tick(1950)
    expect(playhead()).toBe(61)
    expect([hidden(first), hidden(waiting)]).toEqual([true, false])
  })
})
