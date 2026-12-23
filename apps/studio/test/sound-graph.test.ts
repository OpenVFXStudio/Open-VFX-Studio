import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Matrix } from '@ovs/project/sound'
import { FakeContext } from './fakeAudio'

async function load() {
  vi.resetModules()
  const { usePreviewPrefs } = await import('../src/preview/prefs')
  usePreviewPrefs.setState({ volume: 1, muted: false })
  return { ...(await import('../src/preview/soundGraph')), usePreviewPrefs }
}
const whole: Matrix = [1, 0, 0, 1]
const near = (a: readonly number[], b: readonly number[]) => a.forEach((x, i) => expect(x).toBeCloseTo(b[i]!, 6))

beforeEach(() => {
  FakeContext.made = []
  FakeContext.refuse = false
})
afterEach(() => vi.unstubAllGlobals())

describe('the preview’s mixing desk', () => {
  it('routes a playing element through its own gain and strips, its track and the master, once', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { playSound } = await load()
    const el = document.createElement('video')
    playSound(el, { gain: 10 ** (10 / 20), mix: whole, track: 'a' }, true)
    const ctx = FakeContext.made[0]!
    near(ctx.through(el), [3.162278, 0, 0, 3.162278]) // +10 dB, which an element alone cannot play
    expect(el.volume).toBe(1)
    playSound(el, { gain: 0.5, mix: [0.8, 0.2, 0.1, 0.6], track: 'a' }, true)
    near(ctx.through(el), [0.4, 0.1, 0.05, 0.3])
    expect(ctx.sources).toHaveLength(1)
    playSound(document.createElement('audio'), { gain: 1, mix: whole, track: 'b' }, true)
    expect(FakeContext.made).toHaveLength(1)
    expect(ctx.sources).toHaveLength(2)
  })

  it('leaves an element that has not played on its own volume: no audio context until one is needed', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { playSound, resumeAudio } = await load()
    const el = document.createElement('audio')
    playSound(el, { gain: 0.5, mix: whole, track: 'a' }, false)
    resumeAudio()
    expect(FakeContext.made).toHaveLength(0)
    expect(el.volume).toBeCloseTo(0.5)
  })

  it('takes one channel as both sides at the level it is given, and more than two as the render folds them', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { playSound } = await load()
    const el = document.createElement('audio')
    playSound(el, { gain: 1, mix: whole, track: 'a' }, true)
    const first = FakeContext.made[0]!.sources[0]!.node.links[0]!.to
    expect(first).toMatchObject({ channelCount: 2, channelCountMode: 'explicit', channelInterpretation: 'speakers' })
  })

  it('resumes a suspended audio context when asked (playing starts after a click)', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { playSound, resumeAudio } = await load()
    playSound(document.createElement('audio'), { gain: 1, mix: whole, track: 'a' }, true)
    FakeContext.made[0]!.state = 'suspended'
    const was = FakeContext.made[0]!.resumed
    resumeAudio()
    expect(FakeContext.made[0]!.resumed).toBe(was + 1)
  })

  it('rests when nothing plays, and wakes for the next sound, also when that comes before it has gone to rest', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { playSound, resumeAudio, restAudio } = await load()
    restAudio()
    const el = document.createElement('audio')
    playSound(el, { gain: 1, mix: whole, track: 'a' }, true)
    const ctx = FakeContext.made[0]!
    restAudio()
    restAudio()
    expect(ctx.suspended).toBe(1)
    const was = ctx.resumed
    playSound(el, { gain: 1, mix: whole, track: 'a' }, true)
    expect(ctx.resumed).toBe(was + 1)
    resumeAudio()
    expect(ctx.resumed).toBe(was + 1)
  })

  it('the preview’s own volume and mute come last, after the meters', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { playSound, peaks, usePreviewPrefs } = await load()
    const el = document.createElement('audio')
    playSound(el, { gain: 1, mix: whole, track: 'a' }, true)
    const ctx = FakeContext.made[0]!
    expect(peaks('a')).toEqual([0, 0])
    usePreviewPrefs.getState().setVolume(0.25)
    near(ctx.through(el), [0.25, 0, 0, 0.25])
    usePreviewPrefs.getState().setMuted(true)
    near(ctx.through(el), [0, 0, 0, 0])
    expect(el.muted).toBe(false)
    ctx.analysers.forEach((a, i) => (a.peak = i === 0 ? 0.5 : 0.75))
    expect(peaks('a')).toEqual([0.5, 0.75])
  })

  it('reads the peak of a track and of the master on each side, and nothing for a track that never played', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { playSound, peaks } = await load()
    expect(peaks(null)).toBeNull()
    playSound(document.createElement('audio'), { gain: 1, mix: whole, track: 'a' }, true)
    expect(peaks('ghost')).toBeNull()
    expect(peaks('a')).toEqual([0, 0])
    expect(peaks(null)).toEqual([0, 0])
    const [al, ar, ml, mr] = FakeContext.made[0]!.analysers
    ;[al!.peak, ar!.peak, ml!.peak, mr!.peak] = [0.1, 0.2, 0.3, 1.4]
    expect(peaks('a')).toEqual([expect.closeTo(0.1), expect.closeTo(0.2)])
    expect(peaks(null)).toEqual([expect.closeTo(0.3), expect.closeTo(1.4)])
  })

  it('an element that goes takes its nodes with it', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { playSound, dropSound } = await load()
    const el = document.createElement('audio')
    playSound(el, { gain: 1, mix: whole, track: 'a' }, true)
    dropSound(el)
    near(FakeContext.made[0]!.through(el), [0, 0, 0, 0])
  })

  it('without Web Audio an element plays what it can: level, strips and preview volume, no louder than the file', async () => {
    vi.stubGlobal('AudioContext', undefined)
    const { playSound, peaks, usePreviewPrefs } = await load()
    const el = document.createElement('audio')
    playSound(el, { gain: 3, mix: whole, track: 'a' }, true)
    expect(el.volume).toBe(1)
    usePreviewPrefs.setState({ volume: 0.5 })
    playSound(el, { gain: 0.5, mix: [0.5, 0, 0, 0.5], track: 'a' }, true)
    expect(el.volume).toBeCloseTo(0.125)
    expect(peaks(null)).toBeNull()
  })

  it('a machine that gives no audio context is as one without', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    FakeContext.refuse = true
    const { playSound } = await load()
    const el = document.createElement('audio')
    playSound(el, { gain: 0.5, mix: whole, track: 'a' }, true)
    expect(el.volume).toBeCloseTo(0.5)
  })
})
