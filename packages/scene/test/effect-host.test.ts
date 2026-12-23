// The effect host page (stage 3): one WebGL2 context per clip chain, shader-form effects as programs in it, free-form
// effects in child iframes trading ImageBitmaps by postMessage, an optional grade pass; fed by the render's socket or
// by the studio. jsdom has no WebGL or ImageBitmap: the GL side is a fake painter here (real GL: Tasks 7 and 13).
// Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages (Task 6).
import { afterEach, describe, it, expect, vi } from 'vitest'
import { JSDOM } from 'jsdom'
import {
  configProblem,
  effectHostMain,
  gradeOf,
  nextWanted,
  pageLog,
  planChain,
  readSocketHeader,
  startEffectHost,
  type Painter,
  type Source,
} from '../src/effect-host'
import { pictureRect, shaderPrelude, type HostConfig, type PictureRect, type SettingSpec } from '../src/effect-protocol'

type W = any

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

describe('planChain', () => {
  it('keeps list order across shader and free-form effects, and leaves out failed ones', () => {
    expect(planChain(['free', 'shader', 'shader', 'failed', 'free'])).toEqual([
      { index: 0, kind: 'free' },
      { index: 1, kind: 'shader' },
      { index: 2, kind: 'shader' },
      { index: 4, kind: 'free' },
    ])
  })
})

describe('nextWanted', () => {
  it('while a frame is in flight, a newer wanted frame replaces an older one (latest wins)', () => {
    expect(nextWanted('f1', ['f2', 'f3'])).toEqual({ start: null, keep: 'f3', drop: ['f2'] })
    expect(nextWanted('f1', ['f2'])).toEqual({ start: null, keep: 'f2', drop: [] })
  })

  it('with nothing in flight, the latest wanted frame starts', () => {
    expect(nextWanted(null, ['f2', 'f3'])).toEqual({ start: 'f3', keep: null, drop: ['f2'] })
    expect(nextWanted(null, [])).toEqual({ start: null, keep: null, drop: [] })
  })
})

describe('readSocketHeader', () => {
  it('routes props by index, one object per effect, missing ones empty', () => {
    const h = readSocketHeader(JSON.stringify({ f: 12, t: 0.5, sf: 6, props: [{ a: 1 }, { b: 'x' }] }), 3)
    expect(h).toEqual({ ok: true, frame: 12, time: 0.5, sourceFrame: 6, props: [{ a: 1 }, { b: 'x' }, {}] })
  })

  it('refuses text that is not a frame header', () => {
    for (const text of ['nope', '{"t":0,"sf":0,"props":[]}', '{"f":"1","t":0,"sf":0,"props":[]}', '[1]', '{"f":1,"t":0,"sf":0,"props":{}}']) {
      expect(readSocketHeader(text, 1).ok, text).toBe(false)
    }
  })

  it("reads where the clip's picture lies in the frame (pic: x, y, w, h in pixels), the whole frame without it", () => {
    const h = readSocketHeader(JSON.stringify({ f: 1, t: 0, sf: 0, props: [], pic: [109, 0, 101, 180] }), 1, 320, 180)
    expect(h).toMatchObject({ ok: true, picture: { x: 109, y: 0, w: 101, h: 180 } })
    expect(readSocketHeader(JSON.stringify({ f: 1, t: 0, sf: 0, props: [] }), 1, 320, 180)).toMatchObject({ ok: true, picture: { x: 0, y: 0, w: 320, h: 180 } })
    for (const pic of [[0, 0, 321, 180], [1, 0, 320, 180], [0, 0, 0, 180], [0.5, 0, 10, 10], [0, 0, 10], 'x']) {
      expect(readSocketHeader(JSON.stringify({ f: 1, t: 0, sf: 0, props: [], pic }), 1, 320, 180).ok, JSON.stringify(pic)).toBe(false)
    }
  })
})

describe('pageLog', () => {
  it("gives a compile log's line numbers as the page's own lines", () => {
    const specs: SettingSpec[] = [{ name: 'amount', kind: 'number', min: 0, max: 1, default: 0.5 }]
    const lines = shaderPrelude(specs).split('\n').length - 1
    expect(pageLog(`ERROR: 0:${lines + 3}: 'foo' : undeclared identifier\nERROR: 0:${lines + 7}: x`, lines)).toBe(
      "ERROR: 0:3: 'foo' : undeclared identifier\nERROR: 0:7: x",
    )
  })
})

// ---- the host, with a fake painter --------------------------------------------------------------------------------

type Op = unknown[]

/** A painter that remembers what it was asked to do; `lose()` makes it report a lost context. */
function fakePainter(ops: Op[], name = 'p') {
  let lost = false
  let n = 0
  const p: Painter & { lose(): void; shaders: Map<number, string>; pictures: PictureRect[] } = {
    shaders: new Map(),
    pictures: [],
    addShader(index, glsl) {
      ops.push([name, 'addShader', index])
      if (glsl.includes('BROKEN')) return 'ERROR: 0:1: broken'
      p.shaders.set(index, glsl)
      return null
    },
    setGrade(frag) {
      ops.push([name, 'setGrade', frag])
      return null
    },
    load(source: Source, picture: PictureRect) {
      ops.push([name, 'load', source.kind, source.w, source.h])
      p.pictures.push(picture)
    },
    shader(index, uniforms) {
      ops.push([name, 'shader', index, Object.fromEntries(uniforms.map((u) => [u.name, u.value]))])
    },
    async toBitmap() {
      const id = `${name}-bmp${n++}`
      ops.push([name, 'toBitmap', id])
      return bmp(id) as unknown as ImageBitmap
    },
    fromBitmap(b) {
      ops.push([name, 'fromBitmap', (b as unknown as { id: string }).id])
    },
    grade(u) {
      ops.push([name, 'grade', u.uExposure])
    },
    async present() {
      ops.push([name, 'present'])
    },
    read(out) {
      ops.push([name, 'read', out.length])
      out.fill(7)
    },
    lost: () => lost,
    lose() {
      lost = true
    },
    dispose() {
      ops.push([name, 'dispose'])
    },
  }
  return p
}

class FakeSocket {
  static last: FakeSocket | null = null
  sent: unknown[] = []
  binaryType = 'blob'
  onopen: (() => void) | null = null
  onmessage: ((e: { data: unknown }) => void) | null = null
  onclose: (() => void) | null = null
  closed = false
  constructor(public url: string) {
    FakeSocket.last = this
  }
  send(d: unknown) {
    this.sent.push(d)
  }
  close() {
    this.closed = true
  }
  /** The pump's frame: the header text, then the pixels. */
  frame(header: unknown, bytes: Uint8Array) {
    this.onmessage!({ data: JSON.stringify(header) })
    this.onmessage!({ data: bytes.buffer })
  }
}

const num = (name: string, def = 0): SettingSpec => ({ name, kind: 'number', min: 0, max: 10, default: def })

/** An effect host in jsdom: what it posts to the studio lands in `toParent`, to each page in `toPage[i]`. */
/**
 * jsdom's media elements do nothing: a video that plays as the test says (`_rs` readyState, `_vw`/`_vh` its size,
 * `_vfc` the requestVideoFrameCallback callback; `calls` what was asked of it).
 */
function fakeVideo(w: W) {
  const calls: unknown[][] = []
  const field = (proto: object, name: string, key: string, def: unknown, set?: (el: W, v: unknown) => void) =>
    Object.defineProperty(proto, name, {
      configurable: true,
      get() {
        return this[key] ?? def
      },
      set(v: unknown) {
        this[key] = v
        set?.(this, v)
      },
    })
  const media = w.HTMLMediaElement.prototype
  field(media, 'readyState', '_rs', 0)
  field(media, 'paused', '_paused', true)
  field(media, 'currentTime', '_ct', 0, (_el, v) => calls.push(['seek', v]))
  field(media, 'playbackRate', '_rate', 1, (_el, v) => calls.push(['rate', v]))
  field(w.HTMLVideoElement.prototype, 'videoWidth', '_vw', 0)
  field(w.HTMLVideoElement.prototype, 'videoHeight', '_vh', 0)
  media.play = function () {
    this._paused = false
    calls.push(['play'])
    return Promise.resolve()
  }
  media.pause = function () {
    this._paused = true
    calls.push(['pause'])
  }
  media.load = function () {}
  w.HTMLVideoElement.prototype.requestVideoFrameCallback = function (cb: () => void) {
    this._vfc = cb
    return 1
  }
  w.HTMLVideoElement.prototype.cancelVideoFrameCallback = function () {}
  return calls
}

function host(
  cfg: Partial<HostConfig> & Pick<HostConfig, 'effects'>,
  opts: { source?: { url: string }; WebSocket?: unknown } = {},
) {
  const dom = new JSDOM('<!doctype html><html><head></head><body></body></html>', { pretendToBeVisual: true })
  const w = dom.window as W
  const videoCalls = fakeVideo(w)
  w.createImageBitmap = async () => ({ close() {} })
  const ops: Op[] = []
  const painters: ReturnType<typeof fakePainter>[] = []
  const toParent: any[] = []
  const parent = { postMessage: (data: unknown) => toParent.push(data) }
  const config: HostConfig = { w: 8, h: 4, fps: 10, input: 'bitmap', holdTimeoutMs: 200, ...cfg }
  const handle = startEffectHost(w, config, {
    parent,
    source: opts.source,
    painter: () => {
      const p = fakePainter(ops, `p${painters.length}`)
      painters.push(p)
      return p
    },
    WebSocket: (opts.WebSocket ?? FakeSocket) as unknown as typeof WebSocket,
  })
  const frames = [...w.document.querySelectorAll('iframe')] as HTMLIFrameElement[]
  const toPage: { data: any; transfer?: unknown[] }[][] = frames.map(() => [])
  const pageWins = frames.map((f) => f.contentWindow!)
  pageWins.forEach((pw: W, i) => {
    pw.postMessage = (data: unknown, _o: string, transfer?: unknown[]) => toPage[i]!.push({ data, transfer })
  })
  /** The pages load: the host sends each its fx-init. */
  const load = () => frames.forEach((f) => f.dispatchEvent(new w.Event('load')))
  /** A message to the host from page `i` (or from the studio with `i = 'parent'`). */
  const post = (from: number | 'parent', data: unknown) => {
    const ev = new w.MessageEvent('message', { data })
    Object.defineProperty(ev, 'source', { value: from === 'parent' ? parent : pageWins[from] })
    w.dispatchEvent(ev)
  }
  const until = async (pred: () => boolean, ms = 2000) => {
    const end = Date.now() + ms
    while (!pred()) {
      if (Date.now() > end) throw new Error(`timed out; ops ${JSON.stringify(ops)}; parent ${JSON.stringify(toParent)}`)
      await sleep(2)
    }
  }
  const of = (type: string) => toParent.filter((m) => m.type === type)
  return { w, ops, painters, toParent, toPage, frames, load, post, until, of, handle, config, videoCalls }
}

const GLSL = 'void main() { ovs_color = texture(ovs_input, ovs_uv); }'
const bmp = (id: string) => ({ id, width: 8, height: 4, closed: false, close() { this.closed = true } })
const hostFrame = (frame: number, extra: Record<string, unknown> = {}) => ({
  type: 'ovs:host-frame',
  frame,
  time: frame / 10,
  sourceFrame: frame,
  props: [{ a: frame }, { b: frame }],
  ...extra,
})

describe('the host and its pages', () => {
  it('sends each page fx-init with its place, the frame size and rate; a shader page becomes a program', async () => {
    const h = host({ effects: [{ url: 'u0', specs: [num('a')] }, { url: 'u1', specs: [] }] })
    expect(h.frames.map((f) => f.getAttribute('src'))).toEqual(['u0', 'u1'])
    // Opaque origins, in the render too: a page cannot reach into the host.
    expect(h.frames.map((f) => f.getAttribute('sandbox'))).toEqual(['allow-scripts', 'allow-scripts'])
    h.load()
    // Drawn at the project size (the preview, a render at full size): scale 1.
    expect(h.toPage[0]![0]!.data).toEqual({ type: 'ovs:fx-init', index: 0, w: 8, h: 4, fps: 10, scale: 1 })
    expect(h.toPage[1]![0]!.data).toEqual({ type: 'ovs:fx-init', index: 1, w: 8, h: 4, fps: 10, scale: 1 })
    h.post(0, { type: 'ovs:fx-shader', index: 0, glsl: GLSL })
    h.post(1, { type: 'ovs:fx-ready', index: 1 })
    await h.until(() => h.of('ovs:host-ready').length > 0)
    // The studio counts the free-form pages (each may hold a WebGL context of its own) toward its budget.
    expect(h.of('ovs:host-ready')[0].forms).toEqual(['shader', 'free'])
    expect(h.painters[0]!.shaders.get(0)).toBe(GLSL)
    // The shader page has done its part: its frame is let go.
    expect(h.frames[0]!.isConnected).toBe(false)
    expect(h.frames[1]!.isConnected).toBe(true)
  })

  it('tells its pages the scale a render draws them at (drawn pixels per project pixel)', () => {
    const h = host({ scale: 0.5, effects: [{ url: 'u0', specs: [] }] })
    h.load()
    expect(h.toPage[0]![0]!.data).toEqual({ type: 'ovs:fx-init', index: 0, w: 8, h: 4, fps: 10, scale: 0.5 })
  })

  it('waits for every page to answer before it says it is ready', async () => {
    // A long hold: on a busy PC the usual one is over before the 30 ms are.
    const h = host({ effects: [{ url: 'u0', specs: [] }, { url: 'u1', specs: [] }], holdTimeoutMs: 60_000 })
    h.load()
    h.post(1, { type: 'ovs:fx-ready', index: 1 })
    await sleep(30)
    expect(h.of('ovs:host-ready')).toHaveLength(0)
    h.post(0, { type: 'ovs:fx-shader', index: 0, glsl: GLSL })
    await h.until(() => h.of('ovs:host-ready').length > 0)
  })

  it('takes messages only from its own pages, with their own index', async () => {
    const h = host({ effects: [{ url: 'u0', specs: [] }, { url: 'u1', specs: [] }] })
    h.load()
    h.post(1, { type: 'ovs:fx-shader', index: 0, glsl: GLSL }) // page 1 claiming to be effect 0
    h.post('parent', { type: 'ovs:fx-shader', index: 0, glsl: GLSL })
    await sleep(20)
    expect(h.painters[0]!.shaders.size).toBe(0)
  })

  it('a shader that does not compile fails its effect, named with the log', async () => {
    const h = host({ effects: [{ url: 'u0', specs: [] }] })
    h.load()
    h.post(0, { type: 'ovs:fx-shader', index: 0, glsl: 'void main() { BROKEN }' })
    await h.until(() => h.of('ovs:host-error').length > 0)
    expect(h.of('ovs:host-error')).toEqual([{ type: 'ovs:host-error', effect: 0, message: expect.stringMatching(/broken/) }])
  })

  it('a page that never answers fx-init fails after the hold timeout, and the host is ready without it', async () => {
    const h = host({ effects: [{ url: 'u0', specs: [] }], holdTimeoutMs: 20 })
    h.load()
    await h.until(() => h.of('ovs:host-ready').length > 0, 6000)
    expect(h.of('ovs:host-error')).toEqual([{ type: 'ovs:host-error', effect: 0, message: expect.stringMatching(/did not load/) }])
  })
})

describe('studio mode', () => {
  /** A ready host of [shader a, free-form b], with a picture posted. */
  async function ready(extra: Partial<HostConfig> = {}) {
    const h = host({ effects: [{ url: 'u0', specs: [num('a')] }, { url: 'u1', specs: [num('b')] }], ...extra })
    h.load()
    h.post(0, { type: 'ovs:fx-shader', index: 0, glsl: GLSL })
    h.post(1, { type: 'ovs:fx-ready', index: 1 })
    await h.until(() => h.of('ovs:host-ready').length > 0)
    return h
  }

  it('runs the chain in list order: shader with its props, then the page with its own, then shows it', async () => {
    const h = await ready()
    const picture = bmp('pic')
    h.post('parent', hostFrame(3, { bitmap: picture }))
    await h.until(() => h.toPage[1]!.some((m) => m.data.type === 'ovs:fx-frame'))
    const sent = h.toPage[1]!.find((m) => m.data.type === 'ovs:fx-frame')!
    // The picture fills the 8×4 frame: the page is told so in its own pixels.
    expect(sent.data).toEqual({ type: 'ovs:fx-frame', index: 1, frame: 3, time: 0.3, sourceFrame: 3, props: { b: 3 }, picture: { x: 0, y: 0, w: 8, h: 4 }, input: expect.anything() })
    expect(sent.transfer).toEqual([sent.data.input])
    const out = bmp('out')
    h.post(1, { type: 'ovs:fx-drawn', index: 1, frame: 3, output: out })
    await h.until(() => h.of('ovs:host-drawn').length > 0)
    expect(h.ops.filter((o) => o[1] !== 'addShader')).toEqual([
      ['p0', 'load', 'bitmap', 8, 4],
      ['p0', 'shader', 0, { a: 3 }],
      ['p0', 'toBitmap', 'p0-bmp0'],
      ['p0', 'fromBitmap', 'out'],
      ['p0', 'present'],
    ])
    expect(out.closed).toBe(true)
    expect(h.of('ovs:host-drawn')).toEqual([{ type: 'ovs:host-drawn', frame: 3, time: 0.3, picture: { w: 8, h: 4 } }])
  })

  it('an fx-error of effect 1 passes its input through and posts ovs:host-error once per message', async () => {
    const h = await ready()
    h.post('parent', hostFrame(1, { bitmap: bmp('pic') }))
    await h.until(() => h.toPage[1]!.some((m) => m.data.type === 'ovs:fx-frame'))
    h.post(1, { type: 'ovs:fx-error', index: 1, frame: 1, message: 'boom at 1' })
    await h.until(() => h.of('ovs:host-drawn').length > 0)
    expect(h.of('ovs:host-error')).toEqual([{ type: 'ovs:host-error', effect: 1, message: 'boom at 1' }])
    expect(h.ops.some((o) => o[1] === 'fromBitmap')).toBe(false)
    expect(h.ops.at(-1)).toEqual(['p0', 'present'])

    // Not fatal: the next frame goes to the page again.
    h.post('parent', hostFrame(2))
    await h.until(() => h.toPage[1]!.filter((m) => m.data.type === 'ovs:fx-frame').length > 1)
    h.post(1, { type: 'ovs:fx-drawn', index: 1, frame: 2, output: bmp('o2') })
    await h.until(() => h.of('ovs:host-drawn').length > 1)
    expect(h.of('ovs:host-error')).toHaveLength(1)
  })

  it('a fatal fx-error stops the page getting frames: reported once, passed through after', async () => {
    const h = await ready()
    h.post(1, { type: 'ovs:fx-error', index: 1, message: 'broken page', fatal: true })
    await h.until(() => h.of('ovs:host-error').length > 0)
    for (const f of [1, 2, 3]) {
      h.post('parent', hostFrame(f, f === 1 ? { bitmap: bmp('pic') } : {}))
      await h.until(() => h.of('ovs:host-drawn').length >= f)
    }
    expect(h.toPage[1]!.filter((m) => m.data.type === 'ovs:fx-frame')).toHaveLength(0)
    expect(h.of('ovs:host-error')).toEqual([{ type: 'ovs:host-error', effect: 1, message: 'broken page' }])
    expect(h.ops.filter((o) => o[1] === 'shader')).toHaveLength(3)
  })

  it('keeps one frame in flight per page: frames that come meanwhile wait, and only the latest is drawn', async () => {
    const h = await ready()
    h.post('parent', hostFrame(1, { bitmap: bmp('pic') }))
    await h.until(() => h.toPage[1]!.some((m) => m.data.type === 'ovs:fx-frame'))
    for (const f of [2, 3, 4]) h.post('parent', hostFrame(f))
    await sleep(20)
    expect(h.toPage[1]!.filter((m) => m.data.type === 'ovs:fx-frame')).toHaveLength(1)
    h.post(1, { type: 'ovs:fx-drawn', index: 1, frame: 1, output: bmp('o1') })
    await h.until(() => h.toPage[1]!.filter((m) => m.data.type === 'ovs:fx-frame').length > 1)
    expect(h.toPage[1]!.filter((m) => m.data.type === 'ovs:fx-frame').map((m) => m.data.frame)).toEqual([1, 4])
    h.post(1, { type: 'ovs:fx-drawn', index: 1, frame: 4, output: bmp('o4') })
    await h.until(() => h.of('ovs:host-drawn').length > 1)
    expect(h.of('ovs:host-drawn').map((m) => m.frame)).toEqual([1, 4])
  })

  it('a page that does not answer a frame in time: passed through, and no frame sent to it until it answers', async () => {
    const h = await ready({ holdTimeoutMs: 10 })
    h.post('parent', hostFrame(1, { bitmap: bmp('pic') }))
    await h.until(() => h.of('ovs:host-drawn').length > 0, 6000)
    expect(h.of('ovs:host-error')).toEqual([{ type: 'ovs:host-error', effect: 1, message: expect.stringMatching(/frame 1/) }])
    h.post('parent', hostFrame(2))
    await h.until(() => h.of('ovs:host-drawn').length > 1)
    expect(h.toPage[1]!.filter((m) => m.data.type === 'ovs:fx-frame')).toHaveLength(1)
    // Its late answer is let go, and then it takes frames again.
    const late = bmp('late')
    h.post(1, { type: 'ovs:fx-drawn', index: 1, frame: 1, output: late })
    await h.until(() => late.closed)
    h.post('parent', hostFrame(3))
    await h.until(() => h.toPage[1]!.filter((m) => m.data.type === 'ovs:fx-frame').length > 1)
  })

  it('grades last, with the uniforms of the frame, when the config has grade.frag', async () => {
    const h = await ready({ grade: { frag: 'void main() {}' } })
    expect(h.ops).toContainEqual(['p0', 'setGrade', 'void main() {}'])
    h.post(1, { type: 'ovs:fx-error', index: 1, message: 'x', fatal: true })
    h.post('parent', hostFrame(1, { bitmap: bmp('pic'), grade: GRADE }))
    await h.until(() => h.of('ovs:host-drawn').length > 0)
    expect(h.ops.slice(-2)).toEqual([['p0', 'grade', 0.5], ['p0', 'present']])
  })

  it('draws a frame whose colour values are not valid without colour, and says so once', async () => {
    const h = await ready({ grade: { frag: 'void main() {}' } })
    h.post(1, { type: 'ovs:fx-error', index: 1, message: 'x', fatal: true })
    h.post('parent', hostFrame(1, { bitmap: bmp('pic'), grade: { ...GRADE, uContrast: Number.NaN } }))
    h.post('parent', hostFrame(2, { grade: { ...GRADE, uWashes: 9 } }))
    await h.until(() => h.of('ovs:host-drawn').length > 0 && h.of('ovs:host-drawn').at(-1).frame === 2)
    expect(h.ops.some((o) => o[1] === 'grade')).toBe(false)
    expect(h.of('ovs:host-error').filter((m) => m.effect === null)).toEqual([
      { type: 'ovs:host-error', effect: null, message: expect.stringMatching(/colour values of frame 1/) },
    ])
  })

  it('a lost context is rebuilt once (programs again, the picture again); lost again, it says so', async () => {
    const h = await ready()
    h.post(1, { type: 'ovs:fx-error', index: 1, message: 'x', fatal: true })
    h.post('parent', hostFrame(1, { bitmap: bmp('pic') }))
    await h.until(() => h.of('ovs:host-drawn').length > 0)
    h.painters[0]!.lose()
    h.post('parent', hostFrame(2))
    await h.until(() => h.of('ovs:host-drawn').length > 1)
    expect(h.painters).toHaveLength(2)
    expect(h.painters[1]!.shaders.get(0)).toBe(GLSL)
    expect(h.ops.filter((o) => o[0] === 'p1' && o[1] !== 'addShader')).toEqual([
      ['p1', 'load', 'bitmap', 8, 4],
      ['p1', 'shader', 0, { a: 2 }],
      ['p1', 'present'],
    ])
    h.painters[1]!.lose()
    h.post('parent', hostFrame(3))
    await h.until(() => h.of('ovs:host-error').some((m) => m.effect === null))
    expect(h.painters).toHaveLength(2)
    expect(h.of('ovs:host-error').filter((m) => m.effect === null)).toEqual([
      { type: 'ovs:host-error', effect: null, message: expect.stringMatching(/WebGL/) },
    ])
  })

  it('takes frames only from its parent', async () => {
    const h = await ready()
    h.post(0, hostFrame(1, { bitmap: bmp('pic') }))
    await sleep(20)
    expect(h.ops.some((o) => o[1] === 'load')).toBe(false)
  })

  it('lets everything go when disposed: pages, the context, the kept picture', async () => {
    const h = await ready()
    const pic = bmp('pic')
    h.post(1, { type: 'ovs:fx-error', index: 1, message: 'x', fatal: true })
    h.post('parent', hostFrame(1, { bitmap: pic }))
    await h.until(() => h.of('ovs:host-drawn').length > 0)
    h.handle.dispose()
    expect(h.ops.at(-1)).toEqual(['p0', 'dispose'])
    expect(h.w.document.querySelectorAll('iframe')).toHaveLength(0)
    expect(pic.closed).toBe(true)
  })
})

describe('socket mode', () => {
  async function ready(effects: HostConfig['effects']) {
    FakeSocket.last = null
    const h = host({ effects, input: 'socket', socketUrl: 'ws://127.0.0.1:9/tok' })
    h.load()
    return h
  }

  it('connects once its pages have answered, and routes the header props by index', async () => {
    const h = await ready([{ url: 'u0', specs: [num('a')] }, { url: 'u1', specs: [num('b')] }])
    await sleep(20)
    expect(FakeSocket.last).toBeNull()
    h.post(0, { type: 'ovs:fx-shader', index: 0, glsl: GLSL })
    h.post(1, { type: 'ovs:fx-ready', index: 1 })
    await h.until(() => FakeSocket.last !== null)
    const ws = FakeSocket.last!
    expect([ws.url, ws.binaryType]).toEqual(['ws://127.0.0.1:9/tok', 'arraybuffer'])

    ws.frame({ f: 5, t: 0.5, sf: 2.5, props: [{ a: 1 }, { b: 2 }] }, new Uint8Array(8 * 4 * 4))
    await h.until(() => h.toPage[1]!.some((m) => m.data.type === 'ovs:fx-frame'))
    const sent = h.toPage[1]!.find((m) => m.data.type === 'ovs:fx-frame')!.data
    expect([sent.frame, sent.time, sent.sourceFrame, sent.props]).toEqual([5, 0.5, 2.5, { b: 2 }])
    expect(h.ops).toContainEqual(['p0', 'shader', 0, { a: 1 }])
    expect(h.ops).toContainEqual(['p0', 'load', 'bytes', 8, 4])
    // No pic in the header: the picture is the whole frame.
    expect(h.painters[0]!.pictures).toEqual([{ x: 0, y: 0, w: 8, h: 4 }])
    h.post(1, { type: 'ovs:fx-drawn', index: 1, frame: 5, output: bmp('o') })
    await h.until(() => ws.sent.length > 0)
    const reply = ws.sent[0] as Uint8Array
    expect(reply).toBeInstanceOf(Uint8Array)
    expect([reply.length, reply[0]]).toEqual([8 * 4 * 4, 7])
    expect(h.toParent).toEqual([])
  })

  it("hands the painter and every free-form page where the clip's picture lies (the header's pic)", async () => {
    const h = await ready([{ url: 'u0', specs: [num('a')] }, { url: 'u1', specs: [num('b')] }])
    h.post(0, { type: 'ovs:fx-shader', index: 0, glsl: GLSL })
    h.post(1, { type: 'ovs:fx-ready', index: 1 })
    await h.until(() => FakeSocket.last !== null)
    const ws = FakeSocket.last!
    ws.frame({ f: 5, t: 0.5, sf: 2.5, props: [{}, {}], pic: [3, 0, 2, 4] }, new Uint8Array(8 * 4 * 4))
    await h.until(() => h.toPage[1]!.some((m) => m.data.type === 'ovs:fx-frame'))
    expect(h.painters[0]!.pictures).toEqual([{ x: 3, y: 0, w: 2, h: 4 }])
    expect(h.toPage[1]!.find((m) => m.data.type === 'ovs:fx-frame')!.data.picture).toEqual({ x: 3, y: 0, w: 2, h: 4 })
  })

  it('answers an effect error with its text naming the effect (strict: no pixels)', async () => {
    const h = await ready([{ url: 'u0', specs: [] }, { url: 'u1', specs: [] }])
    h.post(0, { type: 'ovs:fx-shader', index: 0, glsl: GLSL })
    h.post(1, { type: 'ovs:fx-ready', index: 1 })
    await h.until(() => FakeSocket.last !== null)
    const ws = FakeSocket.last!
    ws.frame({ f: 3, t: 0.3, sf: 3, props: [{}, {}] }, new Uint8Array(128))
    await h.until(() => h.toPage[1]!.some((m) => m.data.type === 'ovs:fx-frame'))
    h.post(1, { type: 'ovs:fx-error', index: 1, frame: 3, message: 'threw at 3' })
    await h.until(() => ws.sent.length > 0)
    expect(JSON.parse(ws.sent[0] as string)).toEqual({ error: 'threw at 3', effect: 1 })
  })

  it('a page that failed while loading answers every frame with its error', async () => {
    const h = await ready([{ url: 'u0', specs: [] }])
    h.post(0, { type: 'ovs:fx-error', index: 0, message: 'no main', fatal: true })
    await h.until(() => FakeSocket.last !== null)
    const ws = FakeSocket.last!
    for (const f of [0, 1]) {
      ws.frame({ f, t: 0, sf: 0, props: [{}] }, new Uint8Array(128))
      await h.until(() => ws.sent.length > f)
    }
    expect(ws.sent.map((s) => JSON.parse(s as string))).toEqual([
      { error: 'no main', effect: 0 },
      { error: 'no main', effect: 0 },
    ])
  })

  it('refuses pixels of the wrong size or without a header', async () => {
    const h = await ready([{ url: 'u0', specs: [] }])
    h.post(0, { type: 'ovs:fx-shader', index: 0, glsl: GLSL })
    await h.until(() => FakeSocket.last !== null)
    const ws = FakeSocket.last!
    ws.onmessage!({ data: new Uint8Array(128).buffer })
    await h.until(() => ws.sent.length > 0)
    ws.frame({ f: 0, t: 0, sf: 0, props: [{}] }, new Uint8Array(100))
    await h.until(() => ws.sent.length > 1)
    expect(ws.sent.map((s) => JSON.parse(s as string))).toEqual([
      { error: expect.stringMatching(/header/), effect: null },
      { error: expect.stringMatching(/128/), effect: null },
    ])
  })
})

describe('the host page start', () => {
  it('waits for the body, then refuses a studio config it cannot run, saying why, and starts nothing', async () => {
    const dom = new JSDOM('<!doctype html><html><body></body></html>')
    const w = dom.window as W
    const said: unknown[] = []
    w.parent.postMessage = (d: unknown) => said.push(d)
    expect(w.document.readyState).toBe('loading')
    effectHostMain(w)
    await new Promise((r) => w.document.addEventListener('DOMContentLoaded', r))
    const ev = new w.MessageEvent('message', { data: { type: 'ovs:host-init', config: { w: 8, h: 4, fps: 10, input: 'socket', effects: [] } } })
    Object.defineProperty(ev, 'source', { value: w.parent })
    w.dispatchEvent(ev)
    expect(said).toEqual([{ type: 'ovs:host-error', effect: null, message: expect.stringMatching(/video or bitmap/) }])
    expect(w.document.querySelectorAll('canvas, iframe')).toHaveLength(0)
  })

  it('checks size, rate, input and effects', () => {
    const ok = { w: 1920, h: 1080, fps: 30, input: 'video', effects: [{ url: 'u', specs: [] }] }
    expect(configProblem(ok)).toBeNull()
    for (const bad of [null, { ...ok, w: 0 }, { ...ok, h: 1.5 }, { ...ok, fps: 0 }, { ...ok, input: 'socket' }, { ...ok, effects: [{ url: 1 }] }]) {
      expect(configProblem(bad), JSON.stringify(bad)).not.toBeNull()
    }
  })
})

const GRADE = {
  uExposure: 0.5,
  uContrast: 0,
  uSaturation: 0,
  uTemperature: 0,
  uVibrance: 0,
  uWashColor: new Float32Array(12),
  uWashAmount: new Float32Array(4),
  uWashes: 0,
}

describe('gradeOf', () => {
  it('takes finite numbers of the right count (arrays too), and nothing else', () => {
    expect(gradeOf(GRADE)).toEqual(GRADE)
    expect(gradeOf({ ...GRADE, uWashColor: Array(12).fill(0.5) })!.uWashColor).toEqual(new Float32Array(12).fill(0.5))
    for (const bad of [null, { ...GRADE, uExposure: '1' }, { ...GRADE, uVibrance: Infinity }, { ...GRADE, uWashColor: new Float32Array(3) },
      { ...GRADE, uWashAmount: [0, 0, 0, Number.NaN] }, { ...GRADE, uWashes: 1.5 }, { ...GRADE, uWashes: -1 }]) {
      expect(gradeOf(bad), JSON.stringify(bad)).toBeNull()
    }
  })
})

describe('video mode', () => {
  const URL_ = 'http://127.0.0.1:1/media/__ovs__/mt/cache/proxies/a%20b.mp4'
  async function ready() {
    const h = host({ effects: [{ url: 'u0', specs: [num('a')] }], input: 'video' }, { source: { url: URL_ } })
    h.load()
    h.post(0, { type: 'ovs:fx-shader', index: 0, glsl: GLSL })
    await h.until(() => h.of('ovs:host-ready').length > 0)
    const v = h.w.document.querySelector('video') as W
    return { h, v }
  }
  const has = (v: W, w: number, hh: number) => Object.assign(v, { _rs: 2, _vw: w, _vh: hh })

  it("plays the clip's video muted and with CORS, and draws a paused frame once its seek has landed", async () => {
    const { h, v } = await ready()
    expect([v.crossOrigin, v.muted, v.getAttribute('src')]).toEqual(['anonymous', true, URL_])
    has(v, 1080, 1920)
    h.post('parent', hostFrame(5, { clock: { seek: 0.5, rate: 1, play: false } }))
    await sleep(20)
    expect(h.videoCalls).toContainEqual(['seek', 0.5])
    expect(h.of('ovs:host-drawn')).toHaveLength(0)
    v.dispatchEvent(new h.w.Event('seeked'))
    await h.until(() => h.of('ovs:host-drawn').length > 0)
    // The video's own time comes back with the frame: the studio keeps the video to its clock with it.
    expect(h.of('ovs:host-drawn')).toEqual([{ type: 'ovs:host-drawn', frame: 5, time: 0.5, picture: { w: 1080, h: 1920 }, mediaTime: 0.5 }])
    expect(h.ops).toContainEqual(['p0', 'load', 'video', 1080, 1920])
    // Fitted into the 8×4 frame as the render's pump fits it: the pages get the same rect.
    expect(h.painters[0]!.pictures.at(-1)).toEqual(pictureRect({ w: 1080, h: 1920 }, 8, 4))
    expect(h.painters[0]!.pictures.at(-1)).toEqual({ x: 3, y: 0, w: 2, h: 4 })
  })

  it("a playing video's drawn frames say where the video is (a video that started late is behind its clock)", async () => {
    const { h, v } = await ready()
    has(v, 640, 360)
    h.post('parent', hostFrame(1, { clock: { seek: 2, rate: 1, play: true } }))
    await sleep(20)
    v._ct = 1.75
    v._vfc()
    await h.until(() => h.of('ovs:host-drawn').length > 0)
    expect(h.of('ovs:host-drawn')[0].mediaTime).toBe(1.75)
  })

  it('a frame wanted before the video has loaded is drawn once it has, with the latest values', async () => {
    const { h, v } = await ready()
    h.post('parent', hostFrame(1))
    h.post('parent', hostFrame(2))
    await sleep(20)
    expect(h.of('ovs:host-drawn')).toHaveLength(0)
    has(v, 640, 360)
    v.dispatchEvent(new h.w.Event('loadeddata'))
    await h.until(() => h.of('ovs:host-drawn').length > 0)
    expect(h.of('ovs:host-drawn').map((m) => m.frame)).toEqual([2])
    expect(h.ops).toContainEqual(['p0', 'shader', 0, { a: 2 }])
  })

  it("playing: each new video frame is drawn with the latest values, not each message", async () => {
    const { h, v } = await ready()
    has(v, 640, 360)
    h.post('parent', hostFrame(1, { clock: { rate: 2, play: true } }))
    h.post('parent', hostFrame(2, { clock: { rate: 2, play: true } }))
    await sleep(20)
    expect(h.videoCalls.filter((c) => c[0] === 'play' || c[0] === 'rate')).toEqual([['rate', 2], ['play']])
    expect(h.of('ovs:host-drawn')).toHaveLength(0)
    v._vfc()
    await h.until(() => h.of('ovs:host-drawn').length > 0)
    expect(h.of('ovs:host-drawn').map((m) => m.frame)).toEqual([2])
    // It asks for the next video frame again.
    expect(typeof v._vfc).toBe('function')
    h.post('parent', hostFrame(3, { clock: { rate: 2, play: false } }))
    await h.until(() => h.of('ovs:host-drawn').length > 1)
    expect(h.videoCalls.at(-1)).toEqual(['pause'])
  })

  it('lets the video go when disposed', async () => {
    const { h, v } = await ready()
    h.handle.dispose()
    expect(v.isConnected).toBe(false)
    expect(v.hasAttribute('src')).toBe(false)
  })
})

describe('the render start (window.__OVS_EFFECT_HOST__)', () => {
  afterEach(() => vi.restoreAllMocks())
  const RENDER = { w: 8, h: 4, fps: 10, input: 'socket', socketUrl: 'ws://127.0.0.1:9/tok', holdTimeoutMs: 200, effects: [{ url: 'u0', specs: [] }] }

  it('takes the config and the WebSocket before anything else runs, and leaves neither for pages to change', async () => {
    const dom = new JSDOM('<!doctype html><html><body></body></html>')
    const w = dom.window as W
    FakeSocket.last = null
    w.WebSocket = FakeSocket
    w.__OVS_EFFECT_HOST__ = JSON.parse(JSON.stringify(RENDER))
    const ops: Op[] = []
    effectHostMain(w, { painter: () => fakePainter(ops) })
    expect(w.__OVS_EFFECT_HOST__).toBeUndefined()
    expect(() => {
      w.__OVS_EFFECT_HOST__ = { ...RENDER, socketUrl: 'ws://evil/' }
    }).toThrow()
    w.WebSocket = class {
      constructor() {
        throw new Error('replaced')
      }
    }
    await new Promise((r) => w.document.addEventListener('DOMContentLoaded', r))
    const f = w.document.querySelector('iframe') as HTMLIFrameElement
    expect(f.getAttribute('src')).toBe('u0')
    const ev = new w.MessageEvent('message', { data: { type: 'ovs:fx-shader', index: 0, glsl: GLSL } })
    Object.defineProperty(ev, 'source', { value: f.contentWindow })
    w.dispatchEvent(ev)
    const end = Date.now() + 2000
    while (!FakeSocket.last && Date.now() < end) await sleep(2)
    expect(FakeSocket.last!.url).toBe('ws://127.0.0.1:9/tok')
  })

  it('a render config it cannot run is said on the console, and nothing starts', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {})
    for (const [bad, why] of [
      [{ ...RENDER, socketUrl: undefined }, /socketUrl/],
      [{ ...RENDER, socketUrl: 'http://x/' }, /socketUrl/],
      [{ ...RENDER, input: 'bitmap' }, /socket/],
      [{ ...RENDER, holdTimeoutMs: -1 }, /holdTimeoutMs/],
    ] as const) {
      err.mockClear()
      const w = new JSDOM('<!doctype html><html><body></body></html>').window as W
      w.__OVS_EFFECT_HOST__ = bad
      effectHostMain(w, { painter: () => fakePainter([]) })
      await new Promise((r) => w.document.addEventListener('DOMContentLoaded', r))
      expect(err, JSON.stringify(bad)).toHaveBeenCalledWith(expect.stringMatching(why))
      expect(w.document.querySelectorAll('iframe')).toHaveLength(0)
    }
  })
})

describe('the socket says why it failed', () => {
  afterEach(() => vi.restoreAllMocks())
  async function connecting(WebSocket?: unknown) {
    FakeSocket.last = null
    const h = host({ effects: [{ url: 'u0', specs: [] }], input: 'socket', socketUrl: 'ws://127.0.0.1:9/tok' }, { WebSocket })
    h.load()
    h.post(0, { type: 'ovs:fx-shader', index: 0, glsl: GLSL })
    await h.handle.ready
    return h
  }

  it('a socket that cannot be opened', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {})
    await connecting(class {
      constructor() {
        throw new Error('blocked by policy')
      }
    })
    await sleep(10)
    expect(err).toHaveBeenCalledWith(expect.stringMatching(/ws:\/\/127\.0\.0\.1:9\/tok: blocked by policy/))
  })

  it('a socket that fails or closes before its time; a normal close is quiet', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {})
    await connecting()
    await sleep(10)
    const ws = FakeSocket.last! as FakeSocket & { onerror: () => void; onclose: (e: unknown) => void }
    ws.onclose({ code: 1000, reason: '' })
    expect(err).not.toHaveBeenCalled()
    ws.onerror()
    ws.onclose({ code: 1006, reason: 'gone' })
    expect(err.mock.calls.map((c) => c[0])).toEqual([
      expect.stringMatching(/socket ws:\/\/127\.0\.0\.1:9\/tok failed/),
      expect.stringMatching(/closed \(code 1006: gone\)/),
    ])
  })

  it('one that never opened is tried again, a few times; one that was open is not', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    let made: (FakeSocket & { onclose: (e: unknown) => void })[] = []
    class Counted extends FakeSocket {
      constructor(url: string) {
        super(url)
        made.push(this as never)
      }
    }
    const next = async (n: number) => {
      for (let i = 0; i < 100 && made.length < n; i++) await sleep(20)
      return made.length
    }
    await connecting(Counted)
    expect(await next(1)).toBe(1)
    for (let n = 1; n < 4; n++) {
      made[n - 1]!.onclose({ code: 1006, reason: '' })
      expect(await next(n + 1)).toBe(n + 1)
    }
    expect(new Set(made.map((s) => s.url)).size).toBe(1)
    made[3]!.onclose({ code: 1006, reason: '' })
    await sleep(600)
    expect(made).toHaveLength(4)

    made = []
    const h = await connecting(Counted)
    await next(1)
    made[0]!.onopen!()
    made[0]!.onclose({ code: 1006, reason: '' })
    await sleep(600)
    expect(made).toHaveLength(1)

    made = []
    h.handle.dispose()
    const gone = await connecting(Counted)
    await next(1)
    made[0]!.onclose({ code: 1006, reason: '' })
    gone.handle.dispose()
    await sleep(600)
    expect(made).toHaveLength(1)
  })
})
