// The preview grades a clip's colour and draws its flash through one WebGL shader (grade.frag), keeping the plain
// <video> in place (invisible) for its clock and sound. WebGL is mocked: jsdom has none.
import { afterEach, beforeEach, describe, expect, expectTypeOf, it, vi } from 'vitest'
import { act, cleanup, render, waitFor } from '@testing-library/react'
import { NEUTRAL, type FrameValues } from '@ovs/project/values'
import { Preview } from '../src/preview/Preview'
import { GradedMedia, gradeUniforms, MAX_WASHES, type GradeUniforms } from '../src/preview/GradedMedia'
import type { HostGrade } from '../../../packages/scene/src/effect-protocol'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

type Call = [string, ...unknown[]]

/** A WebGL context that records every call; uniform locations are the uniforms' names. */
function fakeGl(calls: Call[]): WebGLRenderingContext {
  const consts: Record<string, number> = { VERTEX_SHADER: 1, FRAGMENT_SHADER: 2, COMPILE_STATUS: 3, LINK_STATUS: 4 }
  return new Proxy({} as Record<string | symbol, unknown>, {
    get(_t, k) {
      if (typeof k !== 'string') return undefined
      if (k in consts) return consts[k]
      if (/^[A-Z_0-9]+$/.test(k)) return 0x1000
      return (...args: unknown[]) => {
        calls.push([k, ...args])
        if (k === 'getUniformLocation') return args[1]
        if (k === 'getExtension') return args[0] === 'WEBGL_lose_context' ? { loseContext: () => calls.push(['loseContext']) } : null
        if (k === 'getAttribLocation') return 0
        if (k === 'getShaderParameter' || k === 'getProgramParameter') return true
        if (k === 'isContextLost') return false
        if (k.startsWith('create')) return {}
        return undefined
      }
    },
  }) as unknown as WebGLRenderingContext
}

/** The last value each uniform was set to. */
function uniforms(calls: Call[]): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  for (const [k, loc, ...v] of calls) if (/^uniform\d/.test(k)) out[loc as string] = v.length === 1 ? v[0] : v
  return out
}

const calls: Call[] = []
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

beforeEach(() => {
  calls.length = 0
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(((kind: string) => (kind === 'webgl2' || kind === 'webgl' ? fakeGl(calls) : null)) as never)
  // A video that has a picture to draw.
  vi.spyOn(HTMLMediaElement.prototype, 'readyState', 'get').mockReturnValue(4)
  vi.spyOn(HTMLVideoElement.prototype, 'videoWidth', 'get').mockReturnValue(640)
  vi.spyOn(HTMLVideoElement.prototype, 'videoHeight', 'get').mockReturnValue(360)
  HTMLMediaElement.prototype.pause = () => undefined
  HTMLMediaElement.prototype.play = async () => undefined
  vi.stubGlobal('fetch', async (url: string) => {
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 })
    if (String(url) === '/api/session') return ok({ mediaToken: 'tok' })
    return ok({ jobs: [], comments: [], history: { entries: [], runs: [] }, agents: [] })
  })
})

/** The fixture with clipA's fields changed. */
function withClipA(change: (clip: any) => void) {
  const fx = buildFixture()
  const seqs = structuredClone(fx.sequences)
  change(seqs.get(fx.seqId)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA'))
  useStudio.setState({ project: fx.project, sequences: seqs, currentSequence: fx.seqId, playhead: 150, comments: [], selection: [] })
}

describe('GradedMedia', () => {
  it('a clip with colour uses the graded element', async () => {
    withClipA((c) => (c.color = { exposure: 0.5 }))
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    const canvas = container.querySelector('canvas[data-testid="graded-clipA"]') as HTMLCanvasElement
    expect(canvas).toBeTruthy()
    // The video stays in place, invisible: it keeps the clock and the sound.
    const [a, b] = [...container.querySelectorAll('video')]
    expect(canvas.parentElement!.contains(a!)).toBe(true)
    await waitFor(() => expect(a!.style.opacity).toBe('0'))
    // The canvas draws the picture at the video's own size, fitted into the same box.
    expect([canvas.width, canvas.height]).toEqual([640, 360])
    expect(canvas.style.objectFit).toBe('contain')
    expect(uniforms(calls).uExposure).toBe(0.5)
    expect(calls.some(([k]) => k === 'drawArrays')).toBe(true)
    // clipB has neither: the plain video, as today.
    expect(b!.style.opacity).toBe('')
    expect(container.querySelectorAll('canvas')).toHaveLength(1)
  })

  it('a clip with a flash that is on is graded too; one that is off is not', async () => {
    const flash = (on: boolean) => ({ id: 'f1', effect: 'flash', on, settings: { color: '#ff0000' }, channels: { wash: [{ f: 0, v: 0.4 }] } })
    withClipA((c) => (c.effects = [flash(true)]))
    const { container, unmount } = render(<Preview />)
    await waitFor(() => expect(container.querySelector('canvas[data-testid="graded-clipA"]')).toBeTruthy())
    // The canvas is on the page a moment before the effect that draws on it runs.
    await waitFor(() => expect(uniforms(calls).uWashes).toBe(1))
    unmount()
    withClipA((c) => (c.effects = [flash(false)]))
    const again = render(<Preview />)
    await waitFor(() => expect(again.container.querySelectorAll('video')).toHaveLength(2))
    expect(again.container.querySelector('canvas')).toBeNull()
  })

  it('a clip without colour or flash keeps the plain video', async () => {
    withClipA(() => undefined)
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    expect(container.querySelector('canvas')).toBeNull()
    for (const v of container.querySelectorAll('video')) expect(v.style.opacity).toBe('')
    expect(HTMLCanvasElement.prototype.getContext).not.toHaveBeenCalled()
  })

  it('an all-zero colour block takes no WebGL context; a keyed one does', async () => {
    withClipA((c) => (c.color = { exposure: 0, contrast: 0, saturation: 0, temperature: 0, vibrance: 0 }))
    const { container, unmount } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    expect(container.querySelector('canvas')).toBeNull()
    expect(HTMLCanvasElement.prototype.getContext).not.toHaveBeenCalled()
    unmount()
    // Keyed through 0 it still grades (it is 0 only for a moment).
    withClipA((c) => (c.color = { exposure: { keys: [{ f: 0, v: 0 }, { f: 300, v: 0.5 }] } }))
    const again = render(<Preview />)
    await waitFor(() => expect(again.container.querySelector('canvas[data-testid="graded-clipA"]')).toBeTruthy())
  })

  it('while off it does no uniform or key work per frame', () => {
    const spy = vi.spyOn(JSON, 'stringify')
    const v = (exposure: number): FrameValues => ({ ...NEUTRAL, exposure })
    const { rerender } = render(<GradedMedia values={v(0.1)} enabled={false}><video /></GradedMedia>)
    for (let i = 2; i < 10; i++) rerender(<GradedMedia values={v(i / 10)} enabled={false}><video /></GradedMedia>)
    expect(spy).not.toHaveBeenCalled()
    spy.mockRestore()
  })

  it("uniforms follow the frame's values", () => {
    const v = (over: Partial<FrameValues>): FrameValues => ({ ...NEUTRAL, ...over })
    const media = <video src="/x.mp4" />
    const { rerender } = render(<GradedMedia values={v({ exposure: 0.5, contrast: -0.25, saturation: 0.3, temperature: -0.6, vibrance: 0.2 })}>{media}</GradedMedia>)
    expect(uniforms(calls)).toMatchObject({ uExposure: 0.5, uContrast: -0.25, uSaturation: 0.3, uTemperature: -0.6, uVibrance: 0.2, uWashes: 0 })
    const draws = calls.filter(([k]) => k === 'drawArrays').length
    rerender(<GradedMedia values={v({ exposure: -1, washes: [{ color: '#ff8000', amount: 0.4 }, { color: 'nope', amount: 2 }] })}>{media}</GradedMedia>)
    const u = uniforms(calls)
    expect(u).toMatchObject({ uExposure: -1, uContrast: 0, uWashes: 2 })
    // Colours 0..1 (a colour that is not one is white, as in the render); amounts clamped to 0..1.
    expect([...(u.uWashColor as Float32Array)].slice(0, 6)).toEqual([1, 128 / 255, 0, 1, 1, 1].map(Math.fround))
    expect([...(u.uWashAmount as Float32Array)].slice(0, 2)).toEqual([0.4, 1].map(Math.fround))
    expect(calls.filter(([k]) => k === 'drawArrays').length).toBeGreaterThan(draws)
    // A change of values draws again from the picture it has: no second upload of the same frame.
    expect(calls.filter(([k]) => k === 'texImage2D')).toHaveLength(1)
    // The uniforms (the table's, the LUT's and the one colour's among them) are looked up once, when the shader is built.
    const asked = calls.filter(([k]) => k === 'getUniformLocation').map((c) => c.at(-1))
    expect(asked).toEqual(expect.arrayContaining(['uExposure', 'uTable']))
    expect(new Set(asked).size).toBe(asked.length)
  })

  it('a chroma key alone draws the picture, once coming on and again for another key', () => {
    const key = { color: '#1ec832', range: 0.4, edge: 0.2, spill: 0.5 }
    const media = <video src="/x.mp4" />
    const uploads = () => calls.filter(([k]) => k === 'texImage2D').length
    const { rerender } = render(<GradedMedia values={NEUTRAL} enabled={false} chroma={key}>{media}</GradedMedia>)
    const first = uploads()
    expect(first).toBeGreaterThan(0)
    rerender(<GradedMedia values={NEUTRAL} enabled={false} chroma={{ ...key }}>{media}</GradedMedia>)
    expect(uploads()).toBe(first)
    rerender(<GradedMedia values={NEUTRAL} enabled={false} chroma={{ ...key, range: 0.6 }}>{media}</GradedMedia>)
    expect(uploads()).toBeGreaterThan(first)
  })

  it('a fifth flash shows while the first four rest', () => {
    const rest = { color: '#ffffff', amount: 0 }
    render(<GradedMedia values={{ ...NEUTRAL, washes: [rest, rest, rest, rest, { color: '#ff0000', amount: 0.5 }] }}><video src="/x.mp4" /></GradedMedia>)
    const u = uniforms(calls)
    expect(u.uWashes).toBe(1)
    expect([...(u.uWashColor as Float32Array)].slice(0, 3)).toEqual([1, 0, 0])
    expect((u.uWashAmount as Float32Array)[0]).toBe(0.5)
  })

  it('more flashes at once than the shader draws look as the export does, which draws them all', () => {
    // One wash of the render on a level (compose/chain.rs `wash_filter`; grade.frag `wash`).
    const washed = (c: number, color: number, amount: number) => {
      const a = Math.floor(amount * 255 + 1e-3) / 255
      return Math.floor((1 - a) * c + a * Math.floor(color * 255 + 0.5) + 1e-3)
    }
    const colors = ['#ff0000', '#ffffff', '#00ff80', '#101010', '#ffcc00', '#0040ff', '#ffffff']
    for (const amounts of [
      [0.3, 0.2, 0.4, 0.1, 0.25, 0.3, 0.15],
      [0.9, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05],
      [0.001, 0.001, 0.5, 0.02, 0.6, 0.01, 0.3],
      [1, 1, 0.2, 0.2, 0.2, 0.2, 0.2],
    ]) {
      const u = gradeUniforms({ ...NEUTRAL, washes: amounts.map((amount, i) => ({ color: colors[i]!, amount })) })
      expect(u.uWashes).toBe(MAX_WASHES)
      for (const ch of [0, 1, 2])
        for (let level = 0; level < 256; level += 5) {
          const all = amounts.reduce((c, a, i) => washed(c, parseInt(colors[i]!.slice(1 + ch * 2, 3 + ch * 2), 16) / 255, a), level)
          let shown = level
          for (let i = 0; i < u.uWashes; i++) shown = washed(shown, u.uWashColor[i * 3 + ch]!, u.uWashAmount[i]!)
          expect(Math.abs(shown - all), `${amounts}: level ${level} is ${shown}, exported ${all}`).toBeLessThanOrEqual(2)
        }
    }
  })

  it('leaving the screen gives the context back and leaves the video as it was', () => {
    const cancel = vi.fn()
    const proto = HTMLVideoElement.prototype as unknown as Record<string, unknown>
    proto.requestVideoFrameCallback = vi.fn(() => 7)
    proto.cancelVideoFrameCallback = cancel
    try {
      const removed: string[] = []
      const { container, unmount } = render(<GradedMedia values={{ ...NEUTRAL, exposure: 1 }}><video src="/x.mp4" /></GradedMedia>)
      const video = container.querySelector('video')!
      const remove = video.removeEventListener.bind(video)
      video.removeEventListener = ((type: string, fn: EventListener) => {
        removed.push(type)
        remove(type, fn)
      }) as typeof video.removeEventListener
      expect(video.style.opacity).toBe('0')
      unmount()
      expect(cancel).toHaveBeenCalledWith(7)
      expect(removed.sort()).toEqual(['loadeddata', 'seeked'])
      expect(video.style.opacity).toBe('')
      expect(calls.some(([k]) => k === 'loseContext')).toBe(true)
      expect(calls.some(([k]) => k === 'deleteProgram')).toBe(true)
    } finally {
      delete proto.requestVideoFrameCallback
      delete proto.cancelVideoFrameCallback
    }
  })

  it('a lost context comes back on a fresh canvas', async () => {
    const { container } = render(<GradedMedia values={{ ...NEUTRAL, exposure: 1 }}><video src="/x.mp4" /></GradedMedia>)
    const canvas = container.querySelector('canvas')!
    const contexts = vi.mocked(HTMLCanvasElement.prototype.getContext).mock.calls.length
    canvas.dispatchEvent(new Event('webglcontextlost', { cancelable: true }))
    await waitFor(() => expect(container.querySelector('canvas')).not.toBe(canvas))
    expect(container.querySelector('canvas')).toBeTruthy()
    expect(vi.mocked(HTMLCanvasElement.prototype.getContext).mock.calls.length).toBeGreaterThan(contexts)
    expect(container.querySelector('video')!.style.opacity).toBe('0')
  })

  it('no context to be had shows the plain element', async () => {
    vi.mocked(HTMLCanvasElement.prototype.getContext).mockReturnValue(null)
    const { container } = render(<GradedMedia values={{ ...NEUTRAL, exposure: 1 }}><video src="/x.mp4" /></GradedMedia>)
    await waitFor(() => expect(container.querySelector('canvas')).toBeNull())
    expect(container.querySelector('video')!.style.opacity).toBe('')
  })

  it('a shader that does not build says why, frees what it made and shows the plain element', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    vi.mocked(HTMLCanvasElement.prototype.getContext).mockImplementation((() => {
      const gl = fakeGl(calls) as unknown as Record<string, unknown>
      return new Proxy(gl, { get: (t, k) => (k === 'getShaderParameter' ? () => false : k === 'getShaderInfoLog' ? () => 'ERROR: 0:1' : t[k as string]) })
    }) as never)
    const { container } = render(<GradedMedia values={{ ...NEUTRAL, exposure: 1 }}><video src="/x.mp4" /></GradedMedia>)
    await waitFor(() => expect(container.querySelector('canvas')).toBeNull())
    expect(warn).toHaveBeenCalledWith('grade shader did not compile:', 'ERROR: 0:1')
    expect(calls.some(([k]) => k === 'deleteShader')).toBe(true)
    expect(calls.some(([k]) => k === 'deleteProgram')).toBe(true)
    expect(calls.some(([k]) => k === 'loseContext')).toBe(true)
  })

  it('turning grading on and off keeps the same video element', async () => {
    withClipA(() => undefined)
    const { container } = render(<Preview />)
    await waitFor(() => expect(container.querySelectorAll('video')).toHaveLength(2))
    const before = container.querySelectorAll('video')[0]!
    const seqs = structuredClone(useStudio.getState().sequences)
    const clip = seqs.get(useStudio.getState().currentSequence!)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any
    clip.color = { exposure: 0.5 }
    act(() => useStudio.setState({ sequences: seqs }))
    await waitFor(() => expect(container.querySelector('canvas[data-testid="graded-clipA"]')).toBeTruthy())
    expect(container.querySelectorAll('video')[0]).toBe(before)
    const off = structuredClone(seqs)
    delete (off.get(useStudio.getState().currentSequence!)!.tracks.flatMap((t) => t.items).find((i) => i.id === 'clipA') as any).color
    act(() => useStudio.setState({ sequences: off }))
    await waitFor(() => expect(container.querySelector('canvas')).toBeNull())
    expect(container.querySelectorAll('video')[0]).toBe(before)
    expect(before.style.opacity).toBe('')
  })
})

// The effect host's grade pass (packages/scene effect-host) takes these uniforms as the studio makes them.
describe('the effect host grades with the same uniforms', () => {
  it('HostGrade is GradeUniforms', () => {
    expectTypeOf<HostGrade>().toEqualTypeOf<GradeUniforms>()
  })
})
