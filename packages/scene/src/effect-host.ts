// The effect host (stage 3): the OVS-made page that runs one clip's chain of effect pages. It owns one WebGL2 context,
// fits the clip's picture into the project frame (contain, centred, transparent around), runs every shader-form effect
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
// Pictures in the context keep one orientation: a texture's row 0 is the picture's top row (as texImage2D puts it for
// bytes, video and bitmaps alike), so passes between framebuffers need no flips, `ovs_uv` (0,0) is the top left, and
// `readPixels` of the last framebuffer gives rows top-down as the pump wants them. Only a draw onto the canvas (to show
// it, or to make a bitmap of it) flips, since a canvas shows its row 0 at the bottom.
import {
  shaderPrelude,
  uniformValues,
  type EffectFrameIn,
  type HostConfig,
  type HostDrawn,
  type HostError,
  type HostFrame,
  type HostGrade,
  type HostInit,
  type HostReady,
  type SettingSpec,
  type SocketError,
  type UniformValue,
} from './effect-protocol'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Win = any

/** The pages' hold timeout when the config gives none (the render's `HOLD_TIMEOUT_MS`). */
export const HOLD_TIMEOUT_MS = 30_000
/** How long past the hold timeout the host waits for an answer: the page's own timeout reports first, named. */
export const ANSWER_GRACE_MS = 5_000
/** How long a paused video's seek may take before the host draws what it has. */
const SEEK_WAIT_MS = 5_000

// ---- pure parts ---------------------------------------------------------------------------------------------------

export interface Picture {
  w: number
  h: number
}

/** Where a `picture` lands in a `w×h` frame: fitted whole (contain) and centred; fractions kept. */
export function fitRect(picture: Picture, w: number, h: number): { x: number; y: number; w: number; h: number } {
  if (!(picture.w > 0 && picture.h > 0)) return { x: 0, y: 0, w, h }
  const s = Math.min(w / picture.w, h / picture.h)
  const fw = picture.w * s
  const fh = picture.h * s
  return { x: (w - fw) / 2, y: (h - fh) / 2, w: fw, h: fh }
}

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
  | { ok: true; frame: number; time: number; sourceFrame: number; props: Record<string, unknown>[] }
  | { ok: false; error: string }

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)

/** The pump's text message before a frame's pixels (`SocketHeader`), with one props object per effect, by index. */
export function readSocketHeader(text: string, effects: number): HeaderRead {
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
  return { ok: true, frame: v.f as number, time: v.t as number, sourceFrame: v.sf as number, props }
}

/** A compile log with its line numbers (`0:<line>`) counted from the page's own GLSL, not the prelude before it. */
export function pageLog(log: string, preludeLines: number): string {
  return log.replace(/\b0:(\d+)/g, (m, n: string) => (Number(n) > preludeLines ? `0:${Number(n) - preludeLines}` : m))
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

// ---- the GL side --------------------------------------------------------------------------------------------------

/** A picture for the chain: the pump's bytes (rows top-down), the clip's video, or a bitmap the studio posted. */
export type Source =
  | { kind: 'bytes'; data: Uint8Array; w: number; h: number }
  | { kind: 'video'; el: HTMLVideoElement; w: number; h: number }
  | { kind: 'bitmap'; bitmap: ImageBitmap; w: number; h: number }

/** The host's WebGL side (one context); the host drives it. Tests give a fake, since jsdom has no WebGL. */
export interface Painter {
  /** Builds effect `index`'s program from the page's GLSL with `shaderPrelude(specs)` first: the log (page lines) or null. */
  addShader(index: number, glsl: string, specs: readonly SettingSpec[]): string | null
  /** Builds the grade pass from grade.frag: the log or null. */
  setGrade(frag: string): string | null
  /** Makes `source`, fitted into the frame, the current picture. */
  load(source: Source): void
  /** Runs effect `index`'s program on the current picture. */
  shader(index: number, uniforms: UniformValue[], at: { frame: number; time: number }): void
  /** The current picture as a bitmap (for a free-form page). */
  toBitmap(): Promise<ImageBitmap>
  /** Makes a page's output the current picture (stretched to the frame if it is another size). */
  fromBitmap(bitmap: ImageBitmap): void
  /** The grade pass on the current picture. */
  grade(u: HostGrade): void
  /** Shows the current picture on the host's canvas (studio). */
  present(): Promise<void>
  /** The current picture's bytes, rows top-down (socket). */
  read(out: Uint8Array): void
  /** True once the context is lost. */
  lost(): boolean
  /** Frees the GL objects and gives the context back. */
  dispose(): void
}

const ATTRS: WebGLContextAttributes = { premultipliedAlpha: false, preserveDrawingBuffer: true, antialias: false }

/** The quad's vertex shader for effect programs: `ovs_uv` is the frame's (0,0) top left (row 0 = top, see above). */
const VERT = `#version 300 es
in vec2 aPos;
out vec2 ovs_uv;
void main() {
  ovs_uv = aPos * 0.5 + 0.5;
  gl_Position = vec4(aPos, 0.0, 1.0);
}
`

/** Draws `uSrc` into the box `uRect` (pixels, from the top left) of a `uSize` frame, transparent around; `uFlip` for
 * a draw onto the canvas. One program fits the source, shows the result and stretches an odd-sized page output. */
const COPY_FRAG = `#version 300 es
precision highp float;
uniform sampler2D uSrc;
uniform vec4 uRect;
uniform vec2 uSize;
uniform bool uFlip;
in vec2 ovs_uv;
out vec4 color;
void main() {
  vec2 uv = vec2(ovs_uv.x, uFlip ? 1.0 - ovs_uv.y : ovs_uv.y);
  vec2 s = (uv * uSize - uRect.xy) / uRect.zw;
  color = (s.x < 0.0 || s.y < 0.0 || s.x > 1.0 || s.y > 1.0) ? vec4(0.0) : texture(uSrc, s);
}
`

/** grade.frag is GLSL ES 1.00 (it runs on WebGL 1 too): its vertex shader, `vUv` (0,0) the top left. */
const GRADE_VERT =
  'attribute vec2 aPos; varying vec2 vUv; void main() { vUv = aPos * 0.5 + 0.5; gl_Position = vec4(aPos, 0.0, 1.0); }'

const GRADE_UNIFORMS = ['uImage', 'uExposure', 'uContrast', 'uSaturation', 'uTemperature', 'uVibrance', 'uWashColor', 'uWashAmount', 'uWashes'] as const

/**
 * The real painter: a WebGL2 context on an OffscreenCanvas (`w×h`), two ping-pong RGBA8 textures with framebuffers,
 * the source in a texture of its own size. `visible` (studio) shows each result through a `bitmaprenderer` context,
 * so a frame half through its chain (a free-form page's input is drawn onto the GL canvas) is never shown. Null when
 * there is no WebGL2.
 */
export function createGlPainter(win: Win, w: number, h: number, visible: HTMLCanvasElement | null): Painter | null {
  const offscreen = typeof win.OffscreenCanvas === 'function'
  const canvas: OffscreenCanvas | HTMLCanvasElement = offscreen ? new win.OffscreenCanvas(w, h) : win.document.createElement('canvas')
  canvas.width = w
  canvas.height = h
  let gl: WebGL2RenderingContext | null = null
  try {
    gl = canvas.getContext('webgl2', ATTRS) as WebGL2RenderingContext | null
  } catch {
    gl = null
  }
  if (!gl) return null
  const g = gl
  let lostEvent = false
  ;(canvas as EventTarget).addEventListener('webglcontextlost', () => {
    lostEvent = true
  })
  const shown = (visible?.getContext('bitmaprenderer') ?? null) as ImageBitmapRenderingContext | null

  // The pictures' own levels and alpha: no colour conversion, no premultiplying, no flips.
  g.pixelStorei(g.UNPACK_FLIP_Y_WEBGL, false)
  g.pixelStorei(g.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false)
  g.pixelStorei(g.UNPACK_COLORSPACE_CONVERSION_WEBGL, g.NONE)
  g.pixelStorei(g.UNPACK_ALIGNMENT, 1)
  g.pixelStorei(g.PACK_ALIGNMENT, 1)

  const shaders: WebGLShader[] = []
  const programs: WebGLProgram[] = []
  /** A program of two shaders, `aPos` at location 0; the fragment shader's (or link) log when it does not build. */
  const program = (vs: string, fs: string): { prog: WebGLProgram } | { error: string } => {
    const make = (type: number, src: string): WebGLShader | string => {
      const s = g.createShader(type)
      if (!s) return 'the shader could not be made (the context may be lost)'
      shaders.push(s)
      g.shaderSource(s, src)
      g.compileShader(s)
      return g.getShaderParameter(s, g.COMPILE_STATUS) ? s : g.getShaderInfoLog(s) || 'the shader did not compile'
    }
    const v = make(g.VERTEX_SHADER, vs)
    if (typeof v === 'string') return { error: v }
    const f = make(g.FRAGMENT_SHADER, fs)
    if (typeof f === 'string') return { error: f }
    const prog = g.createProgram()
    if (!prog) return { error: 'the program could not be made (the context may be lost)' }
    programs.push(prog)
    g.attachShader(prog, v)
    g.attachShader(prog, f)
    g.bindAttribLocation(prog, 0, 'aPos')
    g.linkProgram(prog)
    if (!g.getProgramParameter(prog, g.LINK_STATUS)) return { error: g.getProgramInfoLog(prog) || 'the program did not link' }
    return { prog }
  }
  const locations = (prog: WebGLProgram, names: readonly string[]) =>
    new Map(names.map((n) => [n, g.getUniformLocation(prog, n)] as const))

  const vao = g.createVertexArray()
  g.bindVertexArray(vao)
  const quad = g.createBuffer()
  g.bindBuffer(g.ARRAY_BUFFER, quad)
  g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), g.STATIC_DRAW)
  g.enableVertexAttribArray(0)
  g.vertexAttribPointer(0, 2, g.FLOAT, false, 0, 0)

  const texture = (): WebGLTexture => {
    const t = g.createTexture()!
    g.bindTexture(g.TEXTURE_2D, t)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MIN_FILTER, g.LINEAR)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MAG_FILTER, g.LINEAR)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_WRAP_S, g.CLAMP_TO_EDGE)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_WRAP_T, g.CLAMP_TO_EDGE)
    return t
  }
  const filter = (t: WebGLTexture, exact: boolean) => {
    g.bindTexture(g.TEXTURE_2D, t)
    const f = exact ? g.NEAREST : g.LINEAR
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MIN_FILTER, f)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MAG_FILTER, f)
  }
  /** The source picture at its own size, and a page output of another size. */
  const src = texture()
  const scratch = texture()
  let srcSize: Picture = { w: 0, h: 0 }
  const ping = [texture(), texture()] as const
  const fbo = ping.map((t) => {
    g.bindTexture(g.TEXTURE_2D, t)
    g.texStorage2D(g.TEXTURE_2D, 1, g.RGBA8, w, h)
    const f = g.createFramebuffer()!
    g.bindFramebuffer(g.FRAMEBUFFER, f)
    g.framebufferTexture2D(g.FRAMEBUFFER, g.COLOR_ATTACHMENT0, g.TEXTURE_2D, t, 0)
    return f
  })
  /** Which ping texture holds the current picture. */
  let cur = 0

  const copyBuilt = program(VERT, COPY_FRAG)
  if ('error' in copyBuilt) {
    console.warn('effect host: the copy pass did not build:', copyBuilt.error)
    return null
  }
  const copyProg = copyBuilt.prog
  const copyLoc = locations(copyProg, ['uSrc', 'uRect', 'uSize', 'uFlip'])

  /** Draws with `prog` (its uniforms already set) reading `input` into `target` (null: the canvas). */
  const pass = (prog: WebGLProgram, input: WebGLTexture, target: WebGLFramebuffer | null) => {
    g.bindFramebuffer(g.FRAMEBUFFER, target)
    g.viewport(0, 0, w, h)
    g.useProgram(prog)
    g.activeTexture(g.TEXTURE0)
    g.bindTexture(g.TEXTURE_2D, input)
    g.bindVertexArray(vao)
    g.drawArrays(g.TRIANGLE_STRIP, 0, 4)
  }
  const copy = (input: WebGLTexture, rect: { x: number; y: number; w: number; h: number }, flip: boolean, target: WebGLFramebuffer | null) => {
    g.useProgram(copyProg)
    g.uniform1i(copyLoc.get('uSrc')!, 0)
    g.uniform4f(copyLoc.get('uRect')!, rect.x, rect.y, rect.w, rect.h)
    g.uniform2f(copyLoc.get('uSize')!, w, h)
    g.uniform1i(copyLoc.get('uFlip')!, flip ? 1 : 0)
    pass(copyProg, input, target)
  }
  const full = { x: 0, y: 0, w, h }
  /** Into the other ping texture: `draw` writes it, and it becomes the current picture. */
  const step = (draw: (target: WebGLFramebuffer) => void) => {
    const next = 1 - cur
    draw(fbo[next]!)
    cur = next
  }

  const steps = new Map<number, { prog: WebGLProgram; loc: Map<string, WebGLUniformLocation | null> }>()
  let grade: { prog: WebGLProgram; loc: Map<string, WebGLUniformLocation | null> } | null = null

  const toBitmap = async (): Promise<ImageBitmap> => {
    copy(ping[cur]!, full, true, null)
    return offscreen ? (canvas as OffscreenCanvas).transferToImageBitmap() : win.createImageBitmap(canvas)
  }

  return {
    addShader(index, glsl, specs) {
      const prelude = shaderPrelude(specs)
      const built = program(VERT, prelude + glsl)
      if ('error' in built) return pageLog(built.error, prelude.split('\n').length - 1)
      const names = ['ovs_input', 'ovs_size', 'ovs_time', 'ovs_frame', ...specs.map((s) => s.name)]
      steps.set(index, { prog: built.prog, loc: locations(built.prog, names) })
      return null
    },
    setGrade(frag) {
      const built = program(GRADE_VERT, frag)
      if ('error' in built) return built.error
      grade = { prog: built.prog, loc: locations(built.prog, GRADE_UNIFORMS) }
      return null
    },
    load(source) {
      g.bindTexture(g.TEXTURE_2D, src)
      if (source.kind === 'bytes') {
        if (srcSize.w === source.w && srcSize.h === source.h) {
          g.texSubImage2D(g.TEXTURE_2D, 0, 0, 0, source.w, source.h, g.RGBA, g.UNSIGNED_BYTE, source.data)
        } else {
          g.texImage2D(g.TEXTURE_2D, 0, g.RGBA8, source.w, source.h, 0, g.RGBA, g.UNSIGNED_BYTE, source.data)
        }
      } else {
        g.texImage2D(g.TEXTURE_2D, 0, g.RGBA8, g.RGBA, g.UNSIGNED_BYTE, source.kind === 'video' ? source.el : source.bitmap)
      }
      srcSize = { w: source.w, h: source.h }
      // A picture of the frame's size is copied texel for texel.
      filter(src, source.w === w && source.h === h)
      step((t) => copy(src, fitRect(srcSize, w, h), false, t))
    },
    shader(index, uniforms, at) {
      const s = steps.get(index)
      if (!s) return
      g.useProgram(s.prog)
      const set = (name: string, f: (l: WebGLUniformLocation) => void) => {
        const l = s.loc.get(name)
        if (l) f(l)
      }
      set('ovs_input', (l) => g.uniform1i(l, 0))
      set('ovs_size', (l) => g.uniform2f(l, w, h))
      set('ovs_time', (l) => g.uniform1f(l, at.time))
      set('ovs_frame', (l) => g.uniform1f(l, at.frame))
      for (const u of uniforms) {
        set(u.name, (l) => {
          if (u.type === 'float') g.uniform1f(l, u.value as number)
          else if (u.type === 'bool') g.uniform1i(l, u.value ? 1 : 0)
          else if (u.type === 'int') g.uniform1i(l, u.value as number)
          else g.uniform3f(l, ...(u.value as [number, number, number]))
        })
      }
      step((t) => pass(s.prog, ping[cur]!, t))
    },
    toBitmap,
    fromBitmap(bitmap) {
      if (bitmap.width === w && bitmap.height === h) {
        const next = 1 - cur
        g.bindTexture(g.TEXTURE_2D, ping[next]!)
        g.texSubImage2D(g.TEXTURE_2D, 0, 0, 0, g.RGBA, g.UNSIGNED_BYTE, bitmap)
        cur = next
      } else {
        g.bindTexture(g.TEXTURE_2D, scratch)
        g.texImage2D(g.TEXTURE_2D, 0, g.RGBA8, g.RGBA, g.UNSIGNED_BYTE, bitmap)
        step((t) => copy(scratch, full, false, t))
      }
    },
    grade(u) {
      if (!grade) return
      const { prog, loc } = grade
      g.useProgram(prog)
      g.uniform1i(loc.get('uImage') ?? null, 0)
      g.uniform1f(loc.get('uExposure') ?? null, u.uExposure)
      g.uniform1f(loc.get('uContrast') ?? null, u.uContrast)
      g.uniform1f(loc.get('uSaturation') ?? null, u.uSaturation)
      g.uniform1f(loc.get('uTemperature') ?? null, u.uTemperature)
      g.uniform1f(loc.get('uVibrance') ?? null, u.uVibrance)
      g.uniform3fv(loc.get('uWashColor') ?? null, u.uWashColor)
      g.uniform1fv(loc.get('uWashAmount') ?? null, u.uWashAmount)
      g.uniform1i(loc.get('uWashes') ?? null, u.uWashes)
      step((t) => pass(prog, ping[cur]!, t))
    },
    async present() {
      if (!shown) return
      shown.transferFromImageBitmap(await toBitmap())
    },
    read(out) {
      g.bindFramebuffer(g.FRAMEBUFFER, fbo[cur]!)
      g.readPixels(0, 0, w, h, g.RGBA, g.UNSIGNED_BYTE, out)
    },
    lost: () => lostEvent || g.isContextLost(),
    dispose() {
      for (const t of [src, scratch, ...ping]) g.deleteTexture(t)
      for (const f of fbo) g.deleteFramebuffer(f)
      for (const p of programs) g.deleteProgram(p)
      for (const s of shaders) g.deleteShader(s)
      g.deleteBuffer(quad)
      g.deleteVertexArray(vao)
      // Given back at once: Chromium holds only a few contexts per page (GradedMedia's lesson).
      ;(g.getExtension('WEBGL_lose_context') as WEBGL_lose_context | null)?.loseContext()
    },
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
export function startEffectHost(win: Win, cfg: HostConfig, options: HostOptions = {}): HostHandle {
  const W = cfg.w
  const H = cfg.h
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
  const makePainter = options.painter ?? ((v: HTMLCanvasElement | null) => createGlPainter(win, W, H, v))
  let painter: Painter | null = null
  let rebuilt = false
  /** Why nothing can be drawn any more (no WebGL2, the context lost twice). */
  let dead: string | null = null
  let gradeOk = false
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
    // Not sandboxed here: in the render it shares the host's origin (its own files load as the scene's); in the
    // studio it inherits the host's sandbox.
    frame.setAttribute('aria-hidden', 'true')
    frame.tabIndex = -1
    frame.style.cssText = 'position:fixed;left:0;top:0;width:1px;height:1px;opacity:0;border:0;pointer-events:none'
    frame.addEventListener('load', () => {
      if (page.form === 'pending' || page.form === 'free') {
        frame.contentWindow?.postMessage({ type: 'ovs:fx-init', index, w: W, h: H, fps: cfg.fps }, '*')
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
  const freeStep = async (page: Page, p: Painter, meta: Meta): Promise<string | null> => {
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
    p.load(source)
    for (const s of planChain(pages.map((pg) => pg.form))) {
      const page = pages[s.index]!
      if (s.kind === 'shader') {
        p.shader(s.index, uniformValues(page.specs, meta.props[s.index] ?? {}), meta)
      } else {
        const err = await freeStep(page, p, meta)
        if (painter !== p || p.lost()) return LOST
        if (err !== null && !studio) return { effect: s.index, message: page.failure ?? err }
      }
      if (p.lost()) return LOST
    }
    if (meta.grade && gradeOk) p.grade(meta.grade)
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
  const connect = () => {
    const Ws: typeof WebSocket = options.WebSocket ?? win.WebSocket
    const sock = new Ws(cfg.socketUrl ?? '')
    ws = sock
    sock.binaryType = 'arraybuffer'
    const refuse = (effect: number | null, error: string) => sock.send(JSON.stringify({ error, effect } satisfies SocketError))
    /** The header of the next pixels (or why it could not be read). */
    let header: HeaderRead | null = null
    let queue = Promise.resolve()
    sock.onmessage = (e: MessageEvent) => {
      if (typeof e.data === 'string') {
        header = readSocketHeader(e.data, pages.length)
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
        const r = await draw(meta, () => ({ kind: 'bytes', data: bytes, w: W, h: H }))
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
        const drawn: HostDrawn = { type: 'ovs:host-drawn', frame: w.meta.frame, time: w.meta.time, picture: r.picture }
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

  const onStudio = (m: Record<string, unknown>) => {
    if (m.type !== 'ovs:host-frame') return
    const f = m as unknown as HostFrame
    if (typeof f.frame !== 'number' || !Number.isFinite(f.frame)) return
    const meta: Meta = {
      frame: f.frame,
      time: typeof f.time === 'number' ? f.time : f.frame / cfg.fps,
      sourceFrame: typeof f.sourceFrame === 'number' ? f.sourceFrame : f.frame,
      props: Array.isArray(f.props) ? f.props.map((p) => (isRecord(p) ? p : {})) : [],
      grade: isRecord(f.grade) ? f.grade : undefined,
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
    if (studio) parent.postMessage({ type: 'ovs:host-ready' } satisfies HostReady, '*')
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
 * `window.__OVS_EFFECT_HOST__` before this script; the studio posts `ovs:host-init` instead.
 */
export function effectHostMain(win: Win): void {
  // The host puts its frames and canvas in the body: a script in the head waits for it.
  if (win.document.readyState === 'loading') {
    return void win.document.addEventListener('DOMContentLoaded', () => effectHostMain(win), { once: true })
  }
  const started = (h: HostHandle) => win.addEventListener('pagehide', () => h.dispose())
  const given = win.__OVS_EFFECT_HOST__ as HostConfig | undefined
  if (given) return started(startEffectHost(win, given))
  const onInit = (e: MessageEvent) => {
    const m = e.data as HostInit | null
    if (e.source !== win.parent || !isRecord(m) || m.type !== 'ovs:host-init') return
    win.removeEventListener('message', onInit)
    const why = configProblem(m.config)
    if (why !== null) {
      win.parent.postMessage({ type: 'ovs:host-error', effect: null, message: why } satisfies HostError, '*')
      return
    }
    started(startEffectHost(win, m.config, { source: m.source }))
  }
  win.addEventListener('message', onInit)
}

/** What is wrong with a studio's config, or null. */
export function configProblem(c: unknown): string | null {
  if (!isRecord(c)) return 'the host config is not an object'
  const size = (n: unknown) => typeof n === 'number' && Number.isInteger(n) && n > 0 && n <= 16384
  if (!size(c.w) || !size(c.h)) return 'the host config needs a whole width and height (w, h)'
  if (typeof c.fps !== 'number' || !(c.fps > 0)) return 'the host config needs a frame rate (fps)'
  if (c.input !== 'video' && c.input !== 'bitmap') return 'the studio feeds a host by video or bitmap'
  if (!Array.isArray(c.effects) || !c.effects.every((e) => isRecord(e) && typeof e.url === 'string' && Array.isArray(e.specs))) {
    return 'the host config needs its effects as [{url, specs}]'
  }
  return null
}
