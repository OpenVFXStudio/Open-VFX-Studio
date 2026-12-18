// The runtime injected into effect pages (stage 3): the HTML scene runtime (html-runtime.ts) on the jump clock, plus
// what an effect reads and draws, talking to the effect host (effect-host.ts) by postMessage (effect-protocol.ts):
// - `ovs.input` the clip's picture at the current frame (an ImageBitmap: drawable by canvas and WebGL),
//   `ovs.output` the `w×h` canvas the host reads back, `ovs.props` the settings at the frame (keys worked out,
//   defaults filled in), `ovs.frame`, `ovs.time`, `ovs.sourceFrame` (the clip's key time), `ovs.scale` (drawn pixels
//   per project pixel), `ovs.picture` (where the clip's own picture lies in `ovs.output`, in its pixels), and the kit,
//   `onFrame` and `hold` of the scene runtime;
// - `ovs.shader({glsl})` for the shader form: the page hands its GLSL to the host, which runs it as a program in its
//   own WebGL2 context with `shaderPrelude` put first, and draws nothing itself.
// A page is a pure function of (input, props, frame): the clock jumps to each frame the host asks for, and
// Math.random starts again from the frame number; state kept between frames is not supported.
// Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Calls made in this plan": What a page gets, Shader
// contract, Host structure; Task 5).
import { installHtmlRuntime } from './html-runtime'
import { effectError, type EffectFrameIn, type EffectInit, type PageToHost, type PictureRect } from './effect-protocol'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Win = any

interface Parent {
  postMessage(data: unknown, targetOrigin: string, transfer?: Transferable[]): void
}

export interface EffectRuntimeOptions {
  /** Who the page talks to: the host (`window.parent`, the default). */
  parent?: Parent
}

/** What `ovs.shader` takes: GLSL ES 3.00 fragment source with `void main()` writing `ovs_color`. */
export interface ShaderSpec {
  glsl: string
}

const messageOf = (e: unknown): string => {
  if (typeof e === 'object' && e !== null && 'message' in e && typeof (e as Error).message === 'string') {
    const err = e as Error
    return err.name && err.name !== 'Error' ? `${err.name}: ${err.message}` : err.message
  }
  return String(e)
}

const close = (b: unknown) => {
  try {
    ;(b as { close?: () => void } | null)?.close?.()
  } catch {
    /* already closed */
  }
}

/** A picture rect of finite numbers with a size (anything else: the page is told the whole output). */
const wholeRect = (r: unknown): r is PictureRect => {
  const p = r as Partial<PictureRect> | null
  return !!p && [p.x, p.y, p.w, p.h].every((n) => typeof n === 'number' && Number.isFinite(n)) && p.w! > 0 && p.h! > 0
}

const NO_VERSION =
  'leave #version out of the GLSL given to ovs.shader: OVS puts #version 300 es, precision highp float, ovs_input, ' +
  'ovs_size, ovs_scale, ovs_picture, ovs_time, ovs_frame, ovs_uv, ovs_color and one uniform per setting before it'

export function installEffectRuntime(win: Win, options: EffectRuntimeOptions = {}): void {
  // Once per page.
  if (win.__ovsEffect) return
  win.__ovsEffect = true
  installHtmlRuntime(win, { clock: 'jump' })
  const parent: Parent = options.parent ?? win.parent
  const page = win.__ovs
  const ovs = win.ovs

  /** This page's place in the host's chain: known from `ovs:fx-init`; until then what it would post waits. */
  let index: number | null = null
  const waiting: PageToHost[] = []
  const send = (msg: PageToHost, transfer?: Transferable[]) => {
    if (index === null) return void waiting.push(msg)
    parent.postMessage(msg, '*', transfer)
  }
  /** Why the page draws nothing more, once it has failed outside a frame (fatal: see `EffectFailed`). */
  let broken: string | null = null
  const fatal = (message: string) => {
    if (broken !== null) return
    broken = message
    send(effectError(index ?? -1, message))
  }
  const frameFailed = (message: string, frame: number) => send(effectError(index ?? -1, message, frame))

  // ---- what the page reads ---------------------------------------------------------------------------------
  const cfg = win.__OVS_CONFIG__ ?? {}
  const output: HTMLCanvasElement = win.document.createElement('canvas')
  output.width = cfg.width ?? 1920
  output.height = cfg.height ?? 1080
  let input: unknown = null
  let props: Record<string, unknown> = {}
  let time: number | null = null
  let sourceFrame = 0
  /** Drawn pixels per project pixel (fx-init's `scale`): a length in project pixels is `n * ovs.scale` pixels here. */
  let scale = 1
  /** Where the clip's own picture lies in `ovs.output` (the frame's `picture`; the whole output when it gives none). */
  let picture: PictureRect | null = null
  Object.defineProperties(ovs, {
    input: { get: () => input, enumerable: true },
    output: { value: output, enumerable: true },
    props: { get: () => props, enumerable: true },
    time: { get: () => time ?? ovs.frame / ovs.fps, enumerable: true },
    sourceFrame: { get: () => sourceFrame, enumerable: true },
    scale: { get: () => scale, enumerable: true },
    picture: { get: () => (picture ? { ...picture } : { x: 0, y: 0, w: output.width, h: output.height }), enumerable: true },
  })

  // ---- the shader form -------------------------------------------------------------------------------------
  let form: 'loading' | 'shader' | 'free' = 'loading'
  let glsl: string | null = null
  ovs.shader = (spec: ShaderSpec) => {
    const g = (spec as Partial<ShaderSpec> | undefined)?.glsl
    let why: string | null = null
    if (form !== 'loading' || glsl !== null) {
      why = 'ovs.shader is called once, while the page loads (take ovs.hold() if the GLSL comes later)'
    } else if (typeof g !== 'string') why = 'ovs.shader takes {glsl}: GLSL ES 3.00 source with void main() that writes ovs_color'
    else if (/^\s*#\s*version\b/m.test(g)) why = NO_VERSION
    else if (!/\bvoid\s+main\s*\(\s*(void\s*)?\)/.test(g)) why = 'the GLSL given to ovs.shader has no void main(): it writes ovs_color there'
    if (why !== null) return void fatal(why)
    glsl = g as string
  }

  // ---- errors ----------------------------------------------------------------------------------------------
  /**
   * The frame being drawn and the first error that reached the window while it was (an image's load handler, a
   * rejected promise; timer and rAF errors fail the seek itself). Outside a frame an error is fatal.
   */
  let drawing: number | null = null
  let frameError: string | null = null
  const uncaught = (e: unknown) => {
    const m = messageOf(e)
    if (drawing !== null) frameError ??= m
    else fatal(m)
  }
  win.addEventListener('error', (e: ErrorEvent) => uncaught(e.error ?? e.message))
  win.addEventListener('unhandledrejection', (e: PromiseRejectionEvent) => uncaught(e.reason))

  // ---- frames ----------------------------------------------------------------------------------------------
  /** Draws one frame and answers it: drawn, or an error for that frame (never no answer). */
  const draw = async (m: EffectFrameIn) => {
    if (broken !== null) {
      close(m.input)
      return send(effectError(index ?? -1, broken, m.frame, true))
    }
    if (form === 'shader') {
      close(m.input)
      return frameFailed('a shader-form page draws no frames: the host runs its GLSL', m.frame)
    }
    if (input !== m.input) close(input)
    input = m.input
    props = m.props ?? {}
    time = m.time
    sourceFrame = m.sourceFrame
    picture = wholeRect(m.picture) ? m.picture : null
    drawing = m.frame
    frameError = null
    try {
      await page.seek(m.frame)
    } catch (e) {
      frameError ??= messageOf(e)
    }
    drawing = null
    if (frameError !== null) return frameFailed(frameError, m.frame)
    let bitmap: ImageBitmap
    try {
      // Straight alpha, as the host's WebGL reads it (it uploads a bitmap as it was made): a premultiplied one would
      // have its colours multiplied by alpha twice.
      bitmap = await win.createImageBitmap(output, { premultiplyAlpha: 'none' })
    } catch (e) {
      return frameFailed(messageOf(e), m.frame)
    }
    send({ type: 'ovs:fx-drawn', index: index!, frame: m.frame, output: bitmap }, [bitmap])
  }

  const loaded: Promise<void> = page.ready.then(
    () => {
      if (broken !== null) return
      form = glsl !== null ? 'shader' : 'free'
      if (glsl !== null) send({ type: 'ovs:fx-shader', index: index!, glsl })
      else send({ type: 'ovs:fx-ready', index: index! })
    },
    (e: unknown) => fatal(messageOf(e)),
  )

  // One frame drawn at a time and at most one waiting: a newer frame replaces the waiting one (latest wins).
  let next: EffectFrameIn | null = null
  let pumping = false
  const pump = async () => {
    if (pumping) return
    pumping = true
    try {
      while (next) {
        const m = next
        next = null
        await loaded
        await draw(m).catch((err) => frameFailed(messageOf(err), m.frame))
      }
    } finally {
      pumping = false
    }
  }

  win.addEventListener('message', (e: MessageEvent) => {
    if (e.source !== parent) return
    const m = e.data as EffectInit | EffectFrameIn | null
    if (m?.type === 'ovs:fx-init') {
      if (index !== null) return
      index = m.index
      if (typeof m.scale === 'number' && Number.isFinite(m.scale) && m.scale > 0) scale = m.scale
      win.__OVS_CONFIG__ = { ...(win.__OVS_CONFIG__ ?? {}), fps: m.fps, width: m.w, height: m.h }
      if (output.width !== m.w) output.width = m.w
      if (output.height !== m.h) output.height = m.h
      // What came before the index (an error while loading; the answer, if the page settled first) goes now.
      for (const msg of waiting.splice(0)) send({ ...msg, index: m.index })
    } else if (m?.type === 'ovs:fx-frame') {
      if (next) close(next.input)
      next = m
      void pump()
    }
  })
}
