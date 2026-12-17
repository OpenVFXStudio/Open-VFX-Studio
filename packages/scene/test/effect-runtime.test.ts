// The effect page runtime (stage 3): the HTML scene runtime on a clock that jumps to any frame, plus ovs.input,
// ovs.output, ovs.props, ovs.sourceFrame and ovs.shader, talking to the effect host by postMessage (effect-protocol.ts).
// Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages (Task 5).
import { describe, it, expect } from 'vitest'
import { JSDOM } from 'jsdom'
import { installEffectRuntime } from '../src/effect-runtime'
import { frameSeed, shaderPrelude, uniformValues, type SettingSpec } from '../src/effect-protocol'

type W = any
type Sent = { data: any; origin: string; transfer?: unknown[] }

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

/** An effect page in jsdom under a fake host: what the page posts to its parent lands in `sent`. */
function page(script = '') {
  const dom = new JSDOM('<!doctype html><html><head></head><body></body></html>', {
    runScripts: 'outside-only',
    pretendToBeVisual: true,
  })
  const w = dom.window as W
  const sent: Sent[] = []
  const parent = { postMessage: (data: unknown, origin: string, transfer?: unknown[]) => sent.push({ data, origin, transfer }) }
  // jsdom has no ImageBitmap: a stand-in that remembers what it was made of.
  w.createImageBitmap = async (source: unknown) => ({ of: source, close() {} })
  w.__OVS_CONFIG__ = { holdTimeoutMs: 2000 }
  installEffectRuntime(w, { parent })
  if (script) w.eval(script)
  /** A message from the host (or, with `from`, from someone else). */
  const post = (data: unknown, from: unknown = parent) => {
    const ev = new w.MessageEvent('message', { data })
    Object.defineProperty(ev, 'source', { value: from })
    w.dispatchEvent(ev)
  }
  const of = (type: string) => sent.filter((s) => s.data.type === type)
  const until = async (pred: () => boolean, ms = 3000) => {
    const end = Date.now() + ms
    while (!pred()) {
      if (Date.now() > end) throw new Error(`timed out; sent: ${JSON.stringify(sent.map((s) => s.data))}`)
      await sleep(5)
    }
  }
  return { w, sent, post, of, until, parent }
}

const init = (index = 0, w = 64, h = 32, fps = 10) => ({ type: 'ovs:fx-init', index, w, h, fps })
const bitmap = (id: string) => ({ id, closed: false, close() { this.closed = true } })
const frameMsg = (index: number, frame: number, extra: Record<string, unknown> = {}) => ({
  type: 'ovs:fx-frame',
  index,
  frame,
  time: frame / 10,
  sourceFrame: frame * 0.5,
  props: { amount: frame / 10 },
  input: bitmap(`in${frame}`),
  ...extra,
})

const GLSL = 'void main() {\n  ovs_color = texture(ovs_input, ovs_uv);\n}\n'

describe('a shader-form page', () => {
  it('hands its GLSL to the host, without the prelude, and draws nothing per frame', async () => {
    const p = page(`ovs.shader({ glsl: ${JSON.stringify(GLSL)} })`)
    p.post(init(2))
    await p.until(() => p.sent.length > 0)
    expect(p.sent).toEqual([{ data: { type: 'ovs:fx-shader', index: 2, glsl: GLSL }, origin: '*', transfer: undefined }])
    const input = frameMsg(2, 0)
    p.post(input)
    await sleep(80)
    expect(p.sent).toHaveLength(1)
    expect(input.input.closed).toBe(true)
  })

  it('refuses GLSL without main, with #version, or given twice, naming why', async () => {
    for (const [script, why] of [
      [`ovs.shader({ glsl: 'float f() { return 1.0; }' })`, /void main\(\)/],
      [`ovs.shader({ glsl: '#version 300 es\\nvoid main() {}' })`, /#version/],
      [`ovs.shader({})`, /glsl/],
      [`ovs.shader({ glsl: 'void main() {}' }); ovs.shader({ glsl: 'void main() {}' })`, /once/],
    ] as const) {
      const p = page(script)
      p.post(init(1))
      await p.until(() => p.of('ovs:fx-error').length > 0)
      await sleep(30)
      expect(p.of('ovs:fx-error')[0]!.data.message, script).toMatch(why)
      expect(p.of('ovs:fx-error')[0]!.data.index).toBe(1)
      expect(p.of('ovs:fx-error')[0]!.data).not.toHaveProperty('frame')
      expect(p.of('ovs:fx-shader').length + p.of('ovs:fx-ready').length, script).toBe(0)
    }
  })
})

describe('a free-form page', () => {
  it('runs onFrame once per frame with the frame, time, props and input set, then sends its output', async () => {
    const p = page(`
      window.log = []
      ovs.onFrame((f) => log.push([f, ovs.frame, ovs.time, ovs.sourceFrame, ovs.props.amount, ovs.input.id]))
    `)
    p.post(init(0, 64, 32, 10))
    await p.until(() => p.of('ovs:fx-ready').length > 0)
    expect(p.sent.map((s) => s.data)).toEqual([{ type: 'ovs:fx-ready', index: 0 }])
    const out = p.w.ovs.output
    expect([out.tagName, out.width, out.height]).toEqual(['CANVAS', 64, 32])
    expect([p.w.ovs.width, p.w.ovs.height, p.w.ovs.fps]).toEqual([64, 32, 10])

    const first = frameMsg(0, 4)
    p.post(first)
    await p.until(() => p.of('ovs:fx-drawn').length > 0)
    expect(p.w.log).toEqual([[4, 4, 0.4, 2, 0.4, 'in4']])
    const drawn = p.of('ovs:fx-drawn')[0]!
    expect(drawn.data).toEqual({ type: 'ovs:fx-drawn', index: 0, frame: 4, output: { of: out, close: expect.any(Function) } })
    expect(drawn.origin).toBe('*')
    expect(drawn.transfer).toEqual([drawn.data.output])

    p.post(frameMsg(0, 5))
    await p.until(() => p.of('ovs:fx-drawn').length > 1)
    expect(p.w.log).toHaveLength(2)
    expect(first.input.closed).toBe(true) // the input it no longer shows is let go
  })

  it('sends a frame only after the holds taken for it are released', async () => {
    const p = page(`ovs.onFrame(() => { window.release = ovs.hold('texture') })`)
    p.post(init())
    await p.until(() => p.of('ovs:fx-ready').length > 0)
    p.post(frameMsg(0, 1))
    await sleep(100)
    expect(p.of('ovs:fx-drawn')).toHaveLength(0)
    p.w.release()
    await p.until(() => p.of('ovs:fx-drawn').length > 0)
    expect(p.of('ovs:fx-drawn')[0]!.data.frame).toBe(1)
  })

  it('draws frames 9 then 3: the clock jumps (due timers ran, rAF once per frame), never forward only', async () => {
    const p = page(`
      window.calls = 0
      window.log = []
      requestAnimationFrame(function loop(t) { window.calls++; window.last = t; requestAnimationFrame(loop) })
      setTimeout(() => log.push('t250'), 250)
      setTimeout(() => log.push('t950'), 950)
    `)
    p.post(init(0, 8, 8, 10))
    await p.until(() => p.of('ovs:fx-ready').length > 0)
    p.post(frameMsg(0, 9))
    p.post(frameMsg(0, 3))
    await p.until(() => p.of('ovs:fx-drawn').length === 2)
    expect(p.of('ovs:fx-drawn').map((s) => s.data.frame)).toEqual([9, 3])
    expect(p.of('ovs:fx-error')).toHaveLength(0)
    expect([p.w.calls, p.w.last, p.w.log]).toEqual([2, 300, ['t250']])
    expect(p.w.performance.now()).toBe(300)
  })

  it('Math.random gives the same values at a frame whatever came before', async () => {
    const at7 = async (before: number[]) => {
      const p = page(`ovs.onFrame(() => { window.r = [Math.random(), Math.random()] })`)
      p.post(init())
      await p.until(() => p.of('ovs:fx-ready').length > 0)
      for (const f of [...before, 7]) p.post(frameMsg(0, f))
      await p.until(() => p.of('ovs:fx-drawn').length === before.length + 1)
      return p.w.r as number[]
    }
    const a = await at7([])
    expect(await at7([])).toEqual(a)
    expect(await at7([2, 12])).toEqual(a)
    expect(await at7([8])).toEqual(a)
    const p = page(`ovs.onFrame(() => { window.r = Math.random() })`)
    p.post(init())
    await p.until(() => p.of('ovs:fx-ready').length > 0)
    p.post(frameMsg(0, 8))
    await p.until(() => p.of('ovs:fx-drawn').length === 1)
    expect(p.w.r).not.toBe(a[0])
  })

  it('a throw in onFrame posts ovs:fx-error with the frame, and the next frame draws', async () => {
    const p = page(`ovs.onFrame((f) => { if (f === 3) throw new Error('boom at three') })`)
    p.post(init(4))
    await p.until(() => p.of('ovs:fx-ready').length > 0)
    p.post(frameMsg(4, 3))
    p.post(frameMsg(4, 4))
    await p.until(() => p.of('ovs:fx-drawn').length === 1)
    expect(p.of('ovs:fx-error').map((s) => s.data)).toEqual([
      { type: 'ovs:fx-error', index: 4, frame: 3, message: expect.stringMatching(/boom at three/) },
    ])
    expect(p.of('ovs:fx-drawn')[0]!.data.frame).toBe(4)
  })

  it('an error in a rAF callback during a frame fails that frame too', async () => {
    const p = page(`
      requestAnimationFrame(function loop() {
        if (window.armed) throw new Error('raf broke')
        requestAnimationFrame(loop)
      })
      window.armed = false
    `)
    p.post(init())
    await p.until(() => p.of('ovs:fx-ready').length > 0)
    p.w.armed = true
    p.post(frameMsg(0, 0))
    await p.until(() => p.of('ovs:fx-error').length > 0)
    await sleep(30)
    expect(p.of('ovs:fx-error')[0]!.data).toMatchObject({ frame: 0, message: expect.stringMatching(/raf broke/) })
    expect(p.of('ovs:fx-drawn')).toHaveLength(0)
  })

  it('takes messages only from its parent', async () => {
    const p = page(`window.n = 0; ovs.onFrame(() => window.n++)`)
    p.post(init(0), { postMessage() {} })
    await sleep(60)
    expect(p.sent).toHaveLength(0)
    p.post(init(0))
    await p.until(() => p.of('ovs:fx-ready').length > 0)
    p.post(frameMsg(0, 1), p.w)
    await sleep(80)
    expect(p.w.n).toBe(0)
  })
})

describe('the protocol helpers', () => {
  const specs: SettingSpec[] = [
    { name: 'strength', kind: 'number', min: 0, max: 2, default: 0.5 },
    { name: 'soft', kind: 'toggle', default: true },
    { name: 'tint', kind: 'color', default: '#ff8000' },
    { name: 'mode', kind: 'choice', options: ['screen', 'add', 'multiply'], default: 'add' },
  ]

  it('shaderPrelude declares the inputs and one uniform per setting with its type', () => {
    expect(shaderPrelude(specs)).toBe(
      [
        '#version 300 es',
        'precision highp float;',
        'uniform sampler2D ovs_input;',
        'uniform vec2 ovs_size;',
        'uniform float ovs_time;',
        'uniform float ovs_frame;',
        'in vec2 ovs_uv;',
        'out vec4 ovs_color;',
        'uniform float strength;',
        'uniform bool soft;',
        'uniform vec3 tint;',
        'uniform int mode;',
        '',
      ].join('\n'),
    )
    expect(shaderPrelude([]).split('\n')).toHaveLength(9)
  })

  it('uniformValues reads the props, and the defaults where a prop is missing or of another kind', () => {
    expect(uniformValues(specs, { strength: 1.5, soft: false, tint: '#0080ff', mode: 'multiply' })).toEqual([
      { name: 'strength', type: 'float', value: 1.5 },
      { name: 'soft', type: 'bool', value: false },
      { name: 'tint', type: 'vec3', value: [0, 128 / 255, 1] },
      { name: 'mode', type: 'int', value: 2 },
    ])
    expect(uniformValues(specs, { strength: 'x', soft: 1, tint: 'red', mode: 'nope' })).toEqual([
      { name: 'strength', type: 'float', value: 0.5 },
      { name: 'soft', type: 'bool', value: true },
      { name: 'tint', type: 'vec3', value: [1, 128 / 255, 0] },
      { name: 'mode', type: 'int', value: 1 },
    ])
    expect(uniformValues(specs, {}).map((u) => u.value)).toEqual([0.5, true, [1, 128 / 255, 0], 1])
  })

  it('frameSeed is a 32-bit seed of its own per frame', () => {
    expect(frameSeed(7)).toBe(frameSeed(7))
    const seeds = new Set([0, 1, 2, 3, 7, 8, -1, 100000].map(frameSeed))
    expect(seeds.size).toBe(8)
    for (const s of seeds) expect(Number.isInteger(s) && s >= 0 && s < 2 ** 32).toBe(true)
  })
})
