// The effect host (stage 3): the OVS-made page that runs one clip's chain of effect pages. It owns one WebGL2 context,
// fits the clip's picture into the project frame (contain, centred, transparent around: `pictureRect`, as the render's
// pump; the pump's own pixels come fitted, with the rect in their header) and tells every page where it lies
// (`ovs_picture`, `ovs.picture`), runs every shader-form effect
// as a program in that context (`shaderPrelude` first), every free-form effect in its own child iframe that trades
// ImageBitmaps by postMessage, then an optional grade pass (the studio's grade.frag: colour block and washes), and
// gives the result back: over the render's WebSocket (`input: 'socket'`, `gl.readPixels`) or on its own canvas in the
// studio (`input: 'video' | 'bitmap'`). Messages and config: effect-protocol.ts.
// Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Calls made in this plan": What a page gets, Shader
// contract, Host structure, Transport protocol, Preview grading; Task 6).
//
// Rules the host keeps with its pages: after `ovs:fx-init` it waits for `ovs:fx-shader`, `ovs:fx-ready` or
// `ovs:fx-error` (or its own timeout); a fatal error stops that page getting frames and is reported once; a frame
// error fails that frame only. One frame is in flight per page: a page is sent its next frame only once it has
// answered the last, so the page never replaces a waiting frame (which it would not answer); a page that does not
// answer in time fails that frame and gets no frame until its late answer comes (and is let go).
//
// The WebGL side (`Painter`, `createGlPainter`) is in effect-gl.ts.
import {
  pictureRect,
  uniformValues,
  type EffectFrameIn,
  type HostConfig,
  type HostDrawn,
  type HostError,
  type HostFrame,
  type HostGrade,
  type HostInit,
  type HostReady,
  type PictureRect,
  type SettingSpec,
  type SocketError,
} from './effect-protocol'
import { createGlPainter, type Painter, type Picture, type Source } from './effect-gl'
import { LUT_SIZE_MAX, PICK_POINTS, type LutPixels } from './grade-gl'

export { pageLog, createGlPainter, type Painter, type Picture, type Source } from './effect-gl'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Win = any

/** The pages' hold timeout when the config gives none (the render's `HOLD_TIMEOUT_MS`). */
export const HOLD_TIMEOUT_MS = 30_000
/** How long past the hold timeout the host waits for an answer: the page's own timeout reports first, named. */
export const ANSWER_GRACE_MS = 5_000
/** How long a paused video's seek may take before the host draws what it has. */
const SEEK_WAIT_MS = 5_000

// ---- pure parts ---------------------------------------------------------------------------------------------------

/** What each effect of the chain turned out to be once its page answered (pending: not yet). */
export type PageForm = 'pending' | 'shader' | 'free' | 'failed'

export interface ChainStep {
  index: number
  kind: 'shader' | 'free'
}

/** The passes of a frame, in list order: shader-form effects as programs, free-form ones by their pages; an effect
 * that failed (or has not answered) is left out, so its input passes through. */
export function planChain(forms: readonly PageForm[]): ChainStep[] {
  const steps: ChainStep[] = []
  forms.forEach((form, index) => {
    if (form === 'shader' || form === 'free') steps.push({ index, kind: form })
  })
  return steps
}

/**
 * Which frame to draw next, latest wins: with nothing in flight the newest wanted frame starts; with one in flight the
 * newest waits; every older one is dropped.
 */
export function nextWanted<T>(inflight: T | null, wanted: readonly T[]): { start: T | null; keep: T | null; drop: T[] } {
  if (wanted.length === 0) return { start: null, keep: null, drop: [] }
  const latest = wanted[wanted.length - 1]!
  const drop = wanted.slice(0, -1)
  return inflight === null ? { start: latest, keep: null, drop } : { start: null, keep: latest, drop }
}

export type HeaderRead =
  | { ok: true; frame: number; time: number; sourceFrame: number; props: Record<string, unknown>[]; picture?: PictureRect }
  | { ok: false; error: string }

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)

/**
 * The pump's text message before a frame's pixels (`SocketHeader`), with one props object per effect, by index. Given
 * the frame's size (`w×h`), `picture` is where the clip's picture lies in it (`pic`: whole pixels inside the frame),
 * the whole frame when the header has none.
 */
export function readSocketHeader(text: string, effects: number, w?: number, h?: number): HeaderRead {
  let v: unknown
  try {
    v = JSON.parse(text)
  } catch {
    return { ok: false, error: 'the frame header is not JSON' }
  }
  if (!isRecord(v)) return { ok: false, error: 'the frame header is not an object' }
  for (const k of ['f', 't', 'sf'] as const) {
    if (typeof v[k] !== 'number' || !Number.isFinite(v[k])) return { ok: false, error: `the frame header has no number "${k}"` }
  }
  if (!Array.isArray(v.props) || !v.props.every(isRecord)) {
    return { ok: false, error: 'the frame header\'s "props" is not a list of objects (one per effect)' }
  }
  const given = v.props as Record<string, unknown>[]
  const props = Array.from({ length: effects }, (_, i) => given[i] ?? {})
  let picture: PictureRect | undefined
  if (w !== undefined && h !== undefined) {
    picture = { x: 0, y: 0, w, h }
    if (v.pic !== undefined) {
      const p = v.pic
      const whole = Array.isArray(p) && p.length === 4 && p.every((n) => Number.isInteger(n) && n >= 0)
      if (!whole || !(p[2] > 0 && p[3] > 0 && p[0] + p[2] <= w && p[1] + p[3] <= h)) {
        return { ok: false, error: `the frame header's "pic" is [x, y, width, height] in whole pixels inside the ${w}×${h} frame` }
      }
      picture = { x: p[0], y: p[1], w: p[2], h: p[3] }
    }
  }
  return { ok: true, frame: v.f as number, time: v.t as number, sourceFrame: v.sf as number, props, ...(picture ? { picture } : {}) }
}

const messageOf = (e: unknown): string =>
  typeof e === 'object' && e !== null && typeof (e as Error).message === 'string' ? (e as Error).message : String(e)

const close = (b: unknown) => {
  try {
    ;(b as { close?: () => void } | null)?.close?.()
  } catch {
    /* already closed */
  }
}

// ---- the host -----------------------------------------------------------------------------------------------------

interface Parent {
  postMessage(data: unknown, targetOrigin: string, transfer?: Transferable[]): void
}

export interface HostOptions {
  /** Who the studio is (`window.parent`, the default). */
  parent?: Parent
  /** Video mode: the clip's video (a project file's URL, read with CORS). */
  source?: { url: string }
  /** Makes the GL side (default `createGlPainter`); `visible` is the studio's canvas, null in socket mode. */
  painter?: (visible: HTMLCanvasElement | null) => Painter | null
  /** The WebSocket class (default the window's). */
  WebSocket?: typeof WebSocket
}

export interface HostHandle {
  /** Settles once every page has answered (or failed). */
  ready: Promise<void>
  /** Lets go of everything: pages, socket, video, kept picture, the context. */
  dispose(): void
}

/** A frame's values: as `HostFrame`, props per effect. */
interface Meta {
  frame: number
  time: number
  sourceFrame: number
  props: Record<string, unknown>[]
  grade?: HostGrade
}

type Answer = { output: ImageBitmap } | { error: string }

interface Page {
  index: number
  specs: SettingSpec[]
  frame: HTMLIFrameElement | null
  win: Window | null
  form: PageForm
  glsl: string | null
  failure: string | null
  /** The frame sent and not yet answered; `done` is null once it timed out (the late answer is let go). */
  busy: { frame: number; done: ((a: Answer) => void) | null; timer: number } | null
  settle: () => void
}

type Drawn = { ok: true; picture: Picture } | { ok: false; effect: number | null; message: string } | { ok: 'nothing' }

const LOST = Symbol('lost')

/**
 * Starts a host for `cfg` in `win`: loads each effect's page in a hidden child iframe, and, once they have answered,
 * connects to the pump (socket mode) or tells the studio it is ready (studio mode).
 */
export function startEffectHost(win: Win, given: HostConfig, options: HostOptions = {}): HostHandle {
  // Taken now, as they are: nothing the pages or later scripts do to the config or the window's WebSocket counts.
  const cfg: HostConfig = JSON.parse(JSON.stringify(given))
  const Ws: typeof WebSocket = options.WebSocket ?? win.WebSocket
  const W = cfg.w
  const H = cfg.h
  /** Drawn pixels per project pixel (below 1 when a render draws smaller than the project). */
  const SCALE = cfg.scale ?? 1
  const studio = cfg.input !== 'socket'
  const parent: Parent = options.parent ?? win.parent
  const doc: Document = win.document
  const hold = cfg.holdTimeoutMs ?? HOLD_TIMEOUT_MS
  // Past the page's own hold timeout (which it reports, naming the frame), for a page that cannot answer at all.
  const waitMs = hold + Math.min(ANSWER_GRACE_MS, hold)
  const seconds = (ms: number) => `${Math.round(ms / 100) / 10} s`
  let disposed = false
  const timers = new Set<number>()
  const later = (fn: () => void, ms: number): number => {
    const t: number = win.setTimeout(() => {
      timers.delete(t)
      fn()
    }, ms)
    timers.add(t)
    return t
  }
  const cancel = (t: number) => {
    timers.delete(t)
    win.clearTimeout(t)
  }

  /** Tells the studio, once per failure (the render learns of failures from the frames' answers). */
  const report = (effect: number | null, message: string) => {
    if (studio && !disposed) parent.postMessage({ type: 'ovs:host-error', effect, message } satisfies HostError, '*')
  }

  let visible: HTMLCanvasElement | null = null
  if (studio) {
    doc.body.style.margin = '0'
    doc.body.style.background = 'transparent'
    visible = doc.createElement('canvas')
    visible.width = W
    visible.height = H
    visible.style.cssText = 'position:fixed;left:0;top:0;width:100%;height:100%;display:block'
    doc.body.appendChild(visible)
  }

  // ---- the context, rebuilt once when lost --------------------------------------------------------------------
  const makePainter = options.painter ?? ((v: HTMLCanvasElement | null) => createGlPainter(win, W, H, v, SCALE))
  let painter: Painter | null = null
  let rebuilt = false
  /** Why nothing can be drawn any more (no WebGL2, the context lost twice). */
  let dead: string | null = null
  let gradeOk = false
  /** The points of the LUTs the studio sent, by name (kept over a lost context). */
  const luts = new Map<string, LutPixels>()
  const pages: Page[] = []

  const dropFrame = (page: Page) => {
    page.frame?.remove()
    page.frame = null
    page.win = null
  }
  const fail = (page: Page, message: string) => {
    if (page.form === 'failed') return
    page.form = 'failed'
    page.failure = message
    dropFrame(page)
    if (page.busy) {
      const { done, timer } = page.busy
      cancel(timer)
      page.busy = null
      done?.({ error: message })
    }
    report(page.index, message)
    page.settle()
  }
  /** Builds the programs of a fresh context: every shader-form effect, the grade pass. */
  const fill = (p: Painter, first: boolean) => {
    for (const page of pages) {
      if (page.form !== 'shader' || page.glsl === null) continue
      const err = p.addShader(page.index, page.glsl, page.specs)
      if (err !== null) fail(page, `the shader did not compile: ${err}`)
    }
    if (cfg.grade) {
      const err = p.setGrade(cfg.grade.frag)
      gradeOk = err === null
      if (err !== null && first) report(null, `the colour pass did not compile: ${err}`)
    }
  }
  const NO_GL = 'WebGL2 is not available here, so effects cannot be drawn'
  painter = makePainter(visible)
  if (painter) fill(painter, true)
  else {
    dead = NO_GL
    report(null, dead)
  }
  /** After a lost context: a fresh one, once; lost again, the host gives up and says so. */
  const recover = (): boolean => {
    painter?.dispose()
    painter = null
    if (rebuilt) {
      dead = 'the WebGL context was lost again, so effects cannot be drawn'
      report(null, dead)
      return false
    }
    rebuilt = true
    painter = makePainter(visible)
    if (!painter) {
      dead = NO_GL
      report(null, dead)
      return false
    }
    fill(painter, false)
    return true
  }

  // ---- the pages ----------------------------------------------------------------------------------------------
  const answered: Promise<void>[] = []
  cfg.effects.forEach((effect, index) => {
    let settle!: () => void
    answered.push(new Promise<void>((r) => (settle = r)))
    const frame = doc.createElement('iframe')
    const page: Page = { index, specs: effect.specs, frame, win: null, form: 'pending', glsl: null, failure: null, busy: null, settle }
    pages.push(page)
    // Sandboxed (an opaque origin) in the render too, as in the studio, where it also inherits the host's sandbox:
    // a page cannot reach into the host, its config or its socket.
    frame.setAttribute('sandbox', 'allow-scripts')
    frame.setAttribute('aria-hidden', 'true')
    frame.tabIndex = -1
    frame.style.cssText = 'position:fixed;left:0;top:0;width:1px;height:1px;opacity:0;border:0;pointer-events:none'
    frame.addEventListener('load', () => {
      if (page.form === 'pending' || page.form === 'free') {
        frame.contentWindow?.postMessage({ type: 'ovs:fx-init', index, w: W, h: H, fps: cfg.fps, scale: SCALE }, '*')
      }
    })
    frame.src = effect.url
    doc.body.appendChild(frame)
    page.win = frame.contentWindow
    later(() => {
      if (page.form === 'pending') fail(page, `the effect page did not load within ${seconds(waitMs)} (it never answered)`)
    }, waitMs)
  })
  const ready = Promise.all(answered).then(() => undefined)

  /** A page's answer to the frame it was sent; any other answer (late, stale) is let go. */
  const answer = (page: Page, frame: number, a: Answer) => {
    const busy = page.busy
    if (busy && busy.frame === frame) {
      cancel(busy.timer)
      page.busy = null
      if (busy.done) return busy.done(a)
    }
    if ('output' in a) close(a.output)
  }

  const onPage = (page: Page, m: Record<string, unknown>) => {
    switch (m.type) {
      case 'ovs:fx-shader': {
        if (page.form !== 'pending' || typeof m.glsl !== 'string') return
        page.glsl = m.glsl
        const err = painter ? painter.addShader(page.index, m.glsl, page.specs) : null
        if (err !== null) return fail(page, `the shader did not compile: ${err}`)
        page.form = 'shader'
        // The page has done its part: the host runs its GLSL from now on.
        dropFrame(page)
        return page.settle()
      }
      case 'ovs:fx-ready':
        if (page.form !== 'pending') return
        page.form = 'free'
        return page.settle()
      case 'ovs:fx-error': {
        const message = typeof m.message === 'string' ? m.message : 'the effect page failed'
        const frame = typeof m.frame === 'number' ? m.frame : undefined
        if (m.fatal === true || frame === undefined) return fail(page, message)
        report(page.index, message)
        return answer(page, frame, { error: message })
      }
      case 'ovs:fx-drawn':
        if (typeof m.frame === 'number' && m.output) answer(page, m.frame, { output: m.output as ImageBitmap })
        else close(m.output)
        return
    }
  }

  /** Sends page `page` the current picture and waits for its answer: null when drawn, else why not. */
  // A free-form step goes through 8-bit bitmaps and the page's own canvas (premultiplied inside a 2D one): where the
  // picture is see-through it may land up to one visible level off, in the render too. Only chains of shader-form
  // effects are byte-exact (ruling, Task 6 review).
  const freeStep = async (page: Page, p: Painter, meta: Meta, picture: PictureRect): Promise<string | null> => {
    if (page.busy) return `the effect page is still drawing frame ${page.busy.frame}`
    const input = await p.toBitmap()
    const target = page.win
    if (page.form !== 'free' || !target || disposed) {
      close(input)
      return page.failure ?? 'the effect page is gone'
    }
    const a = await new Promise<Answer>((resolve) => {
      const timer = later(() => {
        if (!page.busy || page.busy.done !== resolve) return
        page.busy.done = null
        const error = `the effect page did not answer frame ${meta.frame} within ${seconds(waitMs)}`
        report(page.index, error)
        resolve({ error })
      }, waitMs)
      page.busy = { frame: meta.frame, done: resolve, timer }
      const msg: EffectFrameIn = {
        type: 'ovs:fx-frame',
        index: page.index,
        frame: meta.frame,
        time: meta.time,
        sourceFrame: meta.sourceFrame,
        props: meta.props[page.index] ?? {},
        picture,
        input,
      }
      target.postMessage(msg, '*', [input])
    })
    if ('error' in a) return a.error
    // A context lost (and rebuilt) while the page drew: the run starts again.
    if (painter === p && !p.lost()) p.fromBitmap(a.output)
    close(a.output)
    return null
  }

  /** One pass of the chain on `source` with `p`. Studio: a failing effect passes its input through; socket: it stops. */
  const runOnce = async (p: Painter, meta: Meta, source: Source): Promise<{ effect: number; message: string } | typeof LOST | null> => {
    if (!studio) {
      const bad = pages.find((pg) => pg.form === 'failed')
      if (bad) return { effect: bad.index, message: bad.failure ?? 'the effect failed' }
    }
    // Where the clip's picture lies: as the pump fitted it (its header says), or fitted here the same way.
    const picture = source.kind === 'bytes' ? (source.picture ?? { x: 0, y: 0, w: W, h: H }) : pictureRect(source, W, H)
    p.load(source, picture)
    for (const s of planChain(pages.map((pg) => pg.form))) {
      const page = pages[s.index]!
      if (s.kind === 'shader') {
        p.shader(s.index, uniformValues(page.specs, meta.props[s.index] ?? {}), meta)
      } else {
        const err = await freeStep(page, p, meta, picture)
        if (painter !== p || p.lost()) return LOST
        if (err !== null && !studio) return { effect: s.index, message: page.failure ?? err }
      }
      if (p.lost()) return LOST
    }
    if (meta.grade && gradeOk) p.grade(meta.grade, meta.grade.uLut === undefined ? undefined : luts.get(meta.grade.uLut))
    return null
  }

  const out = studio ? null : new Uint8Array(W * H * 4)
  /** Draws a frame (and shows it, or reads it into `out`); a lost context is rebuilt and the frame drawn again. */
  const draw = async (meta: Meta, source: () => Source | null): Promise<Drawn> => {
    for (let attempt = 0; attempt < 2; attempt++) {
      if (dead !== null || !painter) return { ok: false, effect: null, message: dead ?? NO_GL }
      if (painter.lost()) {
        if (!recover()) return { ok: false, effect: null, message: dead! }
      }
      const p = painter!
      const src = source()
      if (!src) return { ok: 'nothing' }
      const r = await runOnce(p, meta, src)
      if (disposed) return { ok: 'nothing' }
      if (r === LOST || p.lost()) {
        if (painter === p && !recover()) return { ok: false, effect: null, message: dead! }
        continue
      }
      if (r !== null) return { ok: false, ...r }
      if (out) p.read(out)
      else await p.present()
      if (p.lost()) {
        if (painter === p && !recover()) return { ok: false, effect: null, message: dead! }
        continue
      }
      return { ok: true, picture: { w: src.w, h: src.h } }
    }
    return { ok: false, effect: null, message: dead ?? 'the WebGL context was lost' }
  }

  // ---- socket mode: the render's pump -------------------------------------------------------------------------
  let ws: WebSocket | null = null
  /** The first connection goes through Chrome and the scenes' proxy: one that never opened is tried again, or a whole render
   *  would wait out its time and fail for it. The pump gives nobody else the token. */
  const connect = (more = 3) => {
    const url = cfg.socketUrl ?? ''
    let sock: WebSocket
    try {
      sock = new Ws(url)
    } catch (e) {
      return console.error(`effect host: could not open the pump's socket ${url}: ${messageOf(e)}`)
    }
    ws = sock
    sock.binaryType = 'arraybuffer'
    let opened = false
    sock.onopen = () => {
      opened = true
    }
    sock.onerror = () => console.error(`effect host: the pump's socket ${url} failed`)
    sock.onclose = (e: CloseEvent) => {
      if (!disposed && e.code !== 1000) {
        console.error(`effect host: the pump's socket closed (code ${e.code}${e.reason ? `: ${e.reason}` : ''})`)
        if (!opened && more > 0) later(() => connect(more - 1), 250)
      }
    }
    const refuse = (effect: number | null, error: string) => sock.send(JSON.stringify({ error, effect } satisfies SocketError))
    /** The header of the next pixels (or why it could not be read). */
    let header: HeaderRead | null = null
    let queue = Promise.resolve()
    sock.onmessage = (e: MessageEvent) => {
      if (typeof e.data === 'string') {
        header = readSocketHeader(e.data, pages.length, W, H)
        return
      }
      const h = header
      header = null
      const bytes = new Uint8Array(e.data as ArrayBuffer)
      queue = queue.then(async () => {
        if (disposed) return
        if (!h) return refuse(null, 'pixels came without a frame header before them')
        if (!h.ok) return refuse(null, h.error)
        if (bytes.length !== W * H * 4) return refuse(null, `a frame is ${W * H * 4} bytes (${W}×${H} RGBA); this one was ${bytes.length}`)
        const meta: Meta = { frame: h.frame, time: h.time, sourceFrame: h.sourceFrame, props: h.props }
        const r = await draw(meta, () => ({ kind: 'bytes', data: bytes, w: W, h: H, picture: h.picture }))
        if (disposed) return
        if (r.ok === true) sock.send(out!)
        else if (r.ok === false) refuse(r.effect, r.message)
        else refuse(null, 'nothing was drawn')
      }).catch((err) => refuse(null, messageOf(err)))
    }
  }

  // ---- studio mode: frames posted by the preview --------------------------------------------------------------
  /** The last values asked for (a playing video draws each new frame with them). */
  let latest: Meta | null = null
  /** Bitmap mode: the picture posted last, kept for frames without one (and a rebuilt context). */
  let lastBitmap: ImageBitmap | null = null
  let video: HTMLVideoElement | null = null
  /** A frame was wanted while there was no picture yet: drawn when the video has one. */
  let starved = false
  type Wanted = { meta: Meta; ready?: Promise<void> }
  let inflight: Wanted | null = null
  let waiting: Wanted[] = []
  const want = (w: Wanted) => {
    const r = nextWanted(inflight, [...waiting, w])
    waiting = r.keep ? [r.keep] : []
    if (r.start) void begin(r.start)
  }
  const studioSource = (): Source | null => {
    if (video) {
      if (video.readyState < 2 || !(video.videoWidth > 0)) return null
      return { kind: 'video', el: video, w: video.videoWidth, h: video.videoHeight }
    }
    if (lastBitmap) return { kind: 'bitmap', bitmap: lastBitmap, w: lastBitmap.width, h: lastBitmap.height }
    return null
  }
  const begin = async (w: Wanted) => {
    inflight = w
    try {
      await ready
      if (w.ready) await w.ready
      if (disposed) return
      const r = await draw(w.meta, studioSource)
      if (disposed) return
      starved = r.ok === 'nothing'
      if (r.ok === true) {
        const drawn: HostDrawn = { type: 'ovs:host-drawn', frame: w.meta.frame, time: w.meta.time, picture: r.picture, ...(video ? { mediaTime: video.currentTime } : {}) }
        parent.postMessage(drawn, '*')
      }
    } catch (err) {
      report(null, messageOf(err))
    } finally {
      inflight = null
      const r = nextWanted(null, waiting)
      waiting = r.keep ? [r.keep] : []
      if (r.start && !disposed) void begin(r.start)
    }
  }
  const once = (el: EventTarget, type: string, ms: number) =>
    new Promise<void>((resolve) => {
      const t = later(done, ms)
      function done() {
        cancel(t)
        el.removeEventListener(type, done)
        resolve()
      }
      el.addEventListener(type, done)
    })
  let frameCb = 0
  if (studio && cfg.input === 'video') {
    const v: HTMLVideoElement = doc.createElement('video')
    video = v
    v.crossOrigin = 'anonymous'
    v.muted = true
    v.playsInline = true
    v.preload = 'auto'
    v.style.cssText = 'position:fixed;left:0;top:0;width:1px;height:1px;opacity:0;pointer-events:none'
    v.addEventListener('loadeddata', () => {
      if (starved && latest) want({ meta: latest })
    })
    v.addEventListener('error', () => report(null, "the clip's video did not load"))
    if (options.source?.url) v.src = options.source.url
    else report(null, 'video mode needs the clip\'s video (source.url)')
    doc.body.appendChild(v)
    // Playing: each new video frame is drawn with the latest values.
    const onVideoFrame = () => {
      if (disposed) return
      if (!v.paused && latest) want({ meta: latest })
      frameCb = v.requestVideoFrameCallback(onVideoFrame)
    }
    if (typeof v.requestVideoFrameCallback === 'function') frameCb = v.requestVideoFrameCallback(onVideoFrame)
  }

  let badGradeSaid = false
  const onStudio = (m: Record<string, unknown>) => {
    if (m.type !== 'ovs:host-frame') return
    const f = m as unknown as HostFrame
    if (typeof f.frame !== 'number' || !Number.isFinite(f.frame)) return
    const lut = lutOf(f.lut)
    if (lut) luts.set(lut.name, lut)
    const meta: Meta = {
      frame: f.frame,
      time: typeof f.time === 'number' ? f.time : f.frame / cfg.fps,
      sourceFrame: typeof f.sourceFrame === 'number' ? f.sourceFrame : f.frame,
      props: Array.isArray(f.props) ? f.props.map((p) => (isRecord(p) ? p : {})) : [],
      grade: f.grade === undefined ? undefined : (gradeOf(f.grade) ?? undefined),
    }
    if (f.grade !== undefined && !meta.grade && !badGradeSaid) {
      badGradeSaid = true
      report(null, `the colour values of frame ${f.frame} are not valid (each a finite number, ${MAX_WASHES} washes): drawn without colour`)
    }
    latest = meta
    if (f.bitmap) {
      if (lastBitmap !== f.bitmap) close(lastBitmap)
      lastBitmap = f.bitmap
    }
    const v = video
    if (v && f.clock) {
      const c = f.clock
      if (typeof c.rate === 'number' && c.rate > 0 && v.playbackRate !== c.rate) v.playbackRate = c.rate
      let seeked: Promise<void> | undefined
      if (typeof c.seek === 'number' && Number.isFinite(c.seek)) {
        seeked = once(v, 'seeked', SEEK_WAIT_MS)
        v.currentTime = c.seek
      }
      if (c.play) {
        if (v.paused) void v.play()?.catch?.(() => {})
        // Its own frames draw it (requestVideoFrameCallback); without that, each message does.
        if (typeof v.requestVideoFrameCallback === 'function') return
      } else if (!v.paused) v.pause()
      return want({ meta, ready: seeked })
    }
    want({ meta })
  }

  const onMessage = (e: MessageEvent) => {
    if (disposed || !isRecord(e.data)) return
    if (studio && e.source !== null && e.source === (parent as unknown)) return onStudio(e.data)
    const page = pages.find((pg) => pg.win !== null && pg.win === e.source)
    if (!page || e.data.index !== page.index) {
      if (e.data.type === 'ovs:fx-drawn') close(e.data.output)
      return
    }
    onPage(page, e.data)
  }
  win.addEventListener('message', onMessage)

  void ready.then(() => {
    if (disposed) return
    if (studio) parent.postMessage({ type: 'ovs:host-ready', forms: pages.map((pg) => pg.form) } satisfies HostReady, '*')
    else connect()
  })

  return {
    ready,
    dispose() {
      if (disposed) return
      disposed = true
      win.removeEventListener('message', onMessage)
      for (const t of timers) win.clearTimeout(t)
      timers.clear()
      for (const page of pages) {
        dropFrame(page)
        if (page.busy) page.busy.done?.({ error: 'the host closed' })
        page.busy = null
        page.settle()
      }
      try {
        ws?.close()
      } catch {
        /* closed */
      }
      if (video) {
        if (frameCb && typeof video.cancelVideoFrameCallback === 'function') video.cancelVideoFrameCallback(frameCb)
        video.pause()
        video.removeAttribute('src')
        video.load()
        video.remove()
      }
      close(lastBitmap)
      lastBitmap = null
      painter?.dispose()
      painter = null
      visible?.remove()
    },
  }
}

/**
 * The host page's start (effect-host-entry.ts). The render puts its `HostConfig` on the page as
 * `window.__OVS_EFFECT_HOST__` before this script (taken and removed from the window at once); the studio posts
 * `ovs:host-init` instead. A config the host cannot run is said (console in the render, `ovs:host-error` to the studio)
 * and nothing starts. `options` is for tests.
 */
export function effectHostMain(win: Win, options: Omit<HostOptions, 'source'> = {}): void {
  // The render's config and the WebSocket class, taken before anything else runs; the config gone from the window.
  const given: unknown = win.__OVS_EFFECT_HOST__
  options = { ...options, WebSocket: options.WebSocket ?? win.WebSocket }
  if (given !== undefined) {
    try {
      delete win.__OVS_EFFECT_HOST__
    } catch {
      /* not deletable: shadowed below */
    }
    Object.defineProperty(win, '__OVS_EFFECT_HOST__', { value: undefined, writable: false, configurable: false })
  }
  const go = () => {
    const started = (h: HostHandle) => win.addEventListener('pagehide', () => h.dispose())
    if (given !== undefined) {
      const why = configProblem(given, 'render')
      if (why !== null) return console.error(`effect host: ${why}`)
      return started(startEffectHost(win, given as HostConfig, options))
    }
    const onInit = (e: MessageEvent) => {
      const m = e.data as HostInit | null
      if (e.source !== win.parent || !isRecord(m) || m.type !== 'ovs:host-init') return
      win.removeEventListener('message', onInit)
      const why = configProblem(m.config, 'studio')
      if (why !== null) {
        win.parent.postMessage({ type: 'ovs:host-error', effect: null, message: why } satisfies HostError, '*')
        return
      }
      started(startEffectHost(win, m.config, { ...options, source: isRecord(m.source) && typeof m.source.url === 'string' ? { url: m.source.url } : undefined }))
    }
    win.addEventListener('message', onInit)
  }
  // The host puts its frames and canvas in the body: a script in the head waits for it.
  if (win.document.readyState === 'loading') win.document.addEventListener('DOMContentLoaded', go, { once: true })
  else go()
}

/** What is wrong with a config from the render (socket) or the studio (video, bitmap), or null. */
export function configProblem(c: unknown, from: 'render' | 'studio' = 'studio'): string | null {
  if (!isRecord(c)) return 'the host config is not an object'
  const size = (n: unknown) => typeof n === 'number' && Number.isInteger(n) && n > 0 && n <= 16384
  if (!size(c.w) || !size(c.h)) return 'the host config needs a whole width and height (w, h)'
  if (typeof c.fps !== 'number' || !Number.isFinite(c.fps) || !(c.fps > 0)) return 'the host config needs a frame rate (fps)'
  if (from === 'render') {
    if (c.input !== 'socket') return 'the render feeds a host by socket (input: "socket")'
    if (typeof c.socketUrl !== 'string' || !/^wss?:\/\/./.test(c.socketUrl)) return "the host config needs the pump's socketUrl (ws://…)"
  } else if (c.input !== 'video' && c.input !== 'bitmap') return 'the studio feeds a host by video or bitmap'
  if (!Array.isArray(c.effects) || !c.effects.every((e) => isRecord(e) && typeof e.url === 'string' && Array.isArray(e.specs))) {
    return 'the host config needs its effects as [{url, specs}]'
  }
  if (c.holdTimeoutMs !== undefined && !(typeof c.holdTimeoutMs === 'number' && c.holdTimeoutMs > 0 && Number.isFinite(c.holdTimeoutMs))) {
    return 'the host config\'s holdTimeoutMs is a number of milliseconds above 0'
  }
  if (c.scale !== undefined && !(typeof c.scale === 'number' && Number.isFinite(c.scale) && c.scale > 0 && c.scale <= 1)) {
    return "the host config's scale is a number above 0, at most 1 (drawn pixels per project pixel)"
  }
  if (c.grade !== undefined && !(isRecord(c.grade) && typeof c.grade.frag === 'string')) return "the host config's grade is {frag}"
  return null
}

/** How many washes the grade pass draws (grade.frag, GradedMedia's `MAX_WASHES`). */
export const MAX_WASHES = 4

/** A frame's grade uniforms when every one is a finite number of the right count (the arrays as Float32Array), else null. */
export function gradeOf(g: unknown): HostGrade | null {
  if (!isRecord(g)) return null
  const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)
  for (const k of ['uExposure', 'uContrast', 'uSaturation', 'uTemperature', 'uVibrance'] as const) if (!num(g[k])) return null
  const list = (v: unknown, n: number): Float32Array | null => {
    const a = v instanceof Float32Array || Array.isArray(v) ? Array.from(v as ArrayLike<unknown>) : null
    return a && a.length === n && a.every(num) ? new Float32Array(a as number[]) : null
  }
  const uWashColor = list(g.uWashColor, MAX_WASHES * 3)
  const uWashAmount = list(g.uWashAmount, MAX_WASHES)
  const washes = g.uWashes
  const { uTable, uLut, uLutStrength, uPick, uPickRange, uPickEdge } = g
  if (uTable !== undefined && !(uTable instanceof Uint8Array && uTable.length === 768)) return null
  if (uLut !== undefined && !(typeof uLut === 'string' && num(uLutStrength))) return null
  if (uPick !== undefined && !(uPick instanceof Uint8Array && uPick.length === PICK_POINTS && num(uPickRange) && num(uPickEdge))) return null
  if (!uWashColor || !uWashAmount || !(Number.isInteger(washes) && (washes as number) >= 0 && (washes as number) <= MAX_WASHES)) return null
  return {
    uExposure: g.uExposure as number,
    uContrast: g.uContrast as number,
    uSaturation: g.uSaturation as number,
    uTemperature: g.uTemperature as number,
    uVibrance: g.uVibrance as number,
    uWashColor,
    uWashAmount,
    uWashes: washes as number,
    ...(uTable !== undefined ? { uTable } : {}),
    ...(uLut !== undefined ? { uLut, uLutStrength: uLutStrength as number } : {}),
    ...(uPick !== undefined ? { uPick, uPickRange: uPickRange as number, uPickEdge: uPickEdge as number, uPickInvert: g.uPickInvert === true } : {}),
  }
}

/** A frame's LUT when its texture is as large as its size says (grade-gl.ts `lutPixels`), else null. */
export function lutOf(l: unknown): (LutPixels & { name: string }) | null {
  if (!isRecord(l) || typeof l.name !== 'string' || !(l.data instanceof Uint8Array)) return null
  const { name, size, width, height, data } = l
  if (!Number.isInteger(size) || (size as number) < 2 || (size as number) > LUT_SIZE_MAX) return null
  const s = size as number
  if (width !== s * 8 || height !== s * Math.ceil(s / 8) * 2 || data.length !== width * height * 4) return null
  return { name, size: s, width, height, data }
}
