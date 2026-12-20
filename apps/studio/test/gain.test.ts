import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

/** A stand-in for the Web Audio API: records the graph the preview builds. */
class FakeContext {
  static made: FakeContext[] = []
  state: 'suspended' | 'running' = 'suspended'
  destination = { name: 'speakers' }
  sources: { el: HTMLMediaElement; to: unknown }[] = []
  gains: { gain: { value: number }; to: unknown }[] = []
  resumed = 0
  constructor() {
    FakeContext.made.push(this)
  }
  createMediaElementSource(el: HTMLMediaElement) {
    const src = { el, to: null as unknown, connect: (n: unknown) => (src.to = n) }
    this.sources.push(src)
    return src
  }
  createGain() {
    const g = { gain: { value: 1 }, to: null as unknown, connect: (n: unknown) => (g.to = n) }
    this.gains.push(g)
    return g
  }
  resume() {
    this.resumed++
    this.state = 'running'
    return Promise.resolve()
  }
}

async function load() {
  vi.resetModules()
  return import('../src/preview/gain')
}

beforeEach(() => {
  FakeContext.made = []
})
afterEach(() => vi.unstubAllGlobals())

describe('preview gain (clip volume above 0 dB)', () => {
  it('plays a gain of 1 or less through the element volume, without Web Audio', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { setGain } = await load()
    const el = document.createElement('audio')
    setGain(el, 0.5)
    expect(el.volume).toBeCloseTo(0.5)
    setGain(el, 1)
    expect(el.volume).toBe(1)
    expect(FakeContext.made).toHaveLength(0)
  })

  it('routes an element through a gain node for a gain above 1, once, and keeps it there', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { setGain } = await load()
    const el = document.createElement('video')
    setGain(el, 10 ** (10 / 20)) // +10 dB
    const ctx = FakeContext.made[0]!
    expect(ctx.sources).toHaveLength(1)
    expect(ctx.sources[0]!.el).toBe(el)
    expect(ctx.sources[0]!.to).toBe(ctx.gains[0])
    expect(ctx.gains[0]!.to).toBe(ctx.destination)
    expect(ctx.gains[0]!.gain.value).toBeCloseTo(3.162, 3)
    expect(el.volume).toBe(1) // the whole gain is on the node
    // Later changes go to the same node (an element can be routed only once).
    setGain(el, 0.25)
    expect(ctx.sources).toHaveLength(1)
    expect(ctx.gains[0]!.gain.value).toBeCloseTo(0.25)
    expect(el.volume).toBe(1)
    // A second element shares the one audio context.
    setGain(document.createElement('audio'), 2)
    expect(FakeContext.made).toHaveLength(1)
    expect(ctx.sources).toHaveLength(2)
  })

  it('resumes a suspended audio context when asked (playing starts after a click)', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const { setGain, resumeAudio } = await load()
    resumeAudio() // nothing routed yet: no context made for it
    expect(FakeContext.made).toHaveLength(0)
    setGain(document.createElement('audio'), 2)
    resumeAudio()
    expect(FakeContext.made[0]!.resumed).toBeGreaterThan(0)
  })

  it('falls back to the loudest the element can play when there is no Web Audio', async () => {
    vi.stubGlobal('AudioContext', undefined)
    const { setGain } = await load()
    const el = document.createElement('audio')
    setGain(el, 3)
    expect(el.volume).toBe(1)
  })
})
