// What an effect page and the effect host say to each other (stage 3), and the pure helpers both sides use. All talk
// is postMessage with target origin '*': it works in the render (host and pages share an origin) and in the preview
// (sandboxed, opaque origins) alike. Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Calls made in this
// plan": Shader contract, Host structure; Tasks 5 and 6).
//
// The order of a page's life: the host loads the page in a child iframe and posts `ovs:fx-init`; once the page has
// loaded and settled, it answers `ovs:fx-shader` (a shader-form page: the host runs that GLSL as a program in its own
// WebGL2 context, after `shaderPrelude`, and sends the page no frames) or `ovs:fx-ready` (a free-form page). The host
// then posts `ovs:fx-frame` per frame to a free-form page, which answers `ovs:fx-drawn` (its `ovs.output` as a bitmap)
// or `ovs:fx-error` (see `EffectFailed` for which errors are fatal). A page draws one frame at a time and keeps at most
// one waiting: a newer frame replaces the waiting one (its input closed, no answer), so a host sending faster than the
// page draws gets the latest.
export {
  parseEffectHeader,
  type SettingSpec,
  type EffectHeader,
  type HeaderResult,
} from './effect-header'
import type { SettingSpec } from './effect-header'

/**
 * Host → page, once: which effect of the chain the page is, and the frame it draws (its size and the project's rate).
 * `scale` is drawn pixels per project pixel: 1 at the project size (the preview, a render at full size), below 1 when a
 * render draws smaller than the project (absent from an older host: 1).
 */
export interface EffectInit {
  type: 'ovs:fx-init'
  index: number
  w: number
  h: number
  fps: number
  scale?: number
}

/** Page → host: a shader-form page's GLSL as the page wrote it (no prelude: the host puts `shaderPrelude` first). */
export interface EffectShader {
  type: 'ovs:fx-shader'
  index: number
  glsl: string
}

/** Page → host: a free-form page has loaded and settled; it takes frames now. */
export interface EffectReady {
  type: 'ovs:fx-ready'
  index: number
}

/** Where a clip's own picture lies in the frame, in the frame's pixels (from its top left). */
export interface PictureRect {
  x: number
  y: number
  w: number
  h: number
}

/**
 * Where a `picture` lands in a `w×h` frame: fitted whole and centred, each side rounded to the nearest pixel (never past
 * the frame), the margin before it rounded down; exactly as the render's pump puts it (ffmpeg's
 * `scale=…:force_original_aspect_ratio=decrease,pad=…:(ow-iw)/2:(oh-ih)/2`; Rust `effects::picture_rect`). Both follow
 * conformance/effects/picture.json, so a page gets the same `ovs_picture` in the preview and the render. A picture of
 * no size fills the frame.
 */
export function pictureRect(picture: { w: number; h: number }, w: number, h: number): PictureRect {
  const pw = Math.round(picture.w)
  const ph = Math.round(picture.h)
  if (!(pw > 0 && ph > 0)) return { x: 0, y: 0, w, h }
  // ffmpeg's av_rescale: a·b/c to the nearest, halves up (whole numbers, so no float error).
  const fw = Math.min(Math.floor((h * pw + Math.floor(ph / 2)) / ph), w)
  const fh = Math.min(Math.floor((w * ph + Math.floor(pw / 2)) / pw), h)
  return { x: Math.floor((w - fw) / 2), y: Math.floor((h - fh) / 2), w: fw, h: fh }
}

/**
 * Host → free-form page, per frame: `frame` timeline frames from the clip's first frame, `time = frame / fps`,
 * `sourceFrame` the clip's key time there, `props` every setting at that time (defaults filled in), `picture` where
 * the clip's own picture lies in `ovs.output` (absent from an older host: the whole output), `input` the picture
 * (transferred; the page closes it when the next one comes).
 */
export interface EffectFrameIn {
  type: 'ovs:fx-frame'
  index: number
  frame: number
  time: number
  sourceFrame: number
  props: Record<string, unknown>
  picture?: PictureRect
  input: ImageBitmap
}

/** Page → host: the frame drawn, `ovs.output` as a bitmap (transferred), made with `premultiplyAlpha: 'none'`. */
export interface EffectFrameOut {
  type: 'ovs:fx-drawn'
  index: number
  frame: number
  output: ImageBitmap
}

/**
 * Page → host: the page failed. One rule: an error without a frame is fatal (`fatal: true`: the page failed while
 * loading, in `ovs.shader`, or outside any frame, and draws nothing more); an error with a frame failed that frame
 * only, unless it is marked fatal too, which is how a broken page answers every later frame. Every frame a page
 * takes up is answered (a waiting frame a newer one replaced is not taken up). Make them with `effectError`.
 */
export type EffectFailed =
  | { type: 'ovs:fx-error'; index: number; frame: number; message: string; fatal?: true }
  | { type: 'ovs:fx-error'; index: number; frame?: undefined; message: string; fatal: true }

/** An `ovs:fx-error` by the rule above: without a frame always fatal; with one, fatal when `fatal` says so. */
export function effectError(index: number, message: string, frame?: number, fatal = false): EffectFailed {
  if (frame === undefined) return { type: 'ovs:fx-error', index, message, fatal: true }
  return fatal
    ? { type: 'ovs:fx-error', index, frame, message, fatal: true }
    : { type: 'ovs:fx-error', index, frame, message }
}

/** True when the page that sent `e` draws nothing more (the host stops sending it frames and reports it). */
export const isFatal = (e: EffectFailed): boolean => e.fatal === true

export type HostToPage = EffectInit | EffectFrameIn
export type PageToHost = EffectShader | EffectReady | EffectFrameOut | EffectFailed

// ---- the host and who feeds it (effect-host.ts, Task 6) -------------------------------------------------------------
// The render feeds a host over a WebSocket (`input: 'socket'`): per frame one text message `SocketHeader`, then one
// binary message of w·h·4 bytes (RGBA, rows top-down); the host answers one binary message of the same size, or one
// text message `SocketError`. The studio feeds it by postMessage (`input: 'video' | 'bitmap'`): `HostInit` once, then
// `HostFrame`s; the host answers `HostReady` once its pages have answered, `HostDrawn` per frame shown, `HostError`.

/** One effect of the chain: its page's URL and its header's settings (the uniforms of a shader-form page). */
export interface HostEffect {
  url: string
  specs: SettingSpec[]
}

/**
 * What a host runs: the frame (project size and rate), the chain in order, where pictures come from, and the grade
 * pass (`grade.frag`'s source, drawn last when a frame brings its uniforms). `holdTimeoutMs` is the pages' hold
 * timeout (30 s by default): a page that has not answered fx-init, or a frame, that long and 5 s more has failed.
 */
export interface HostConfig {
  w: number
  h: number
  fps: number
  /** Drawn pixels per project pixel (1 when absent): a render drawing smaller than the project says how much. */
  scale?: number
  effects: HostEffect[]
  input: 'socket' | 'video' | 'bitmap'
  /** Socket mode: the pump's address, with its one-use token. */
  socketUrl?: string
  grade?: { frag: string }
  holdTimeoutMs?: number
}

/** The grade pass's uniforms (the studio's `gradeUniforms`, GradedMedia.tsx: grade.frag's names). */
export interface HostGrade {
  uExposure: number
  uContrast: number
  uSaturation: number
  uTemperature: number
  uVibrance: number
  uWashColor: Float32Array
  uWashAmount: Float32Array
  uWashes: number
  /** The wheels and curves: 256 levels of red, then green, then blue (absent: they change nothing). */
  uTable?: Uint8Array
  /** The LUT by name, and how much of it shows; its points came in a frame's `lut` before. */
  uLut?: string
  uLutStrength?: number
  /** The one colour all of it is kept to: `pickTable` of @ovs/project's pick.ts, with its range, soft edge and whether
   *  it is everything else that changes. */
  uPick?: Uint8Array
  uPickRange?: number
  uPickEdge?: number
  uPickInvert?: boolean
}

/**
 * Pump → host, per frame (text, before the pixels): frame, time, source frame, each effect's props by index, and where
 * the clip's own picture lies in the pixels (`[x, y, w, h]`, `pictureRect`; absent: the whole frame).
 */
export interface SocketHeader {
  f: number
  t: number
  sf: number
  props: Record<string, unknown>[]
  pic?: [number, number, number, number]
}

/** Host → pump in place of the pixels: why the frame was not drawn; `effect` its index in the chain, null the host. */
export interface SocketError {
  error: string
  effect: number | null
}

/** Studio → host, once: the config and, in video mode, the video it plays (a project file's URL, CORS). */
export interface HostInit {
  type: 'ovs:host-init'
  config: HostConfig
  source?: { url: string }
}

/**
 * Studio → host, per frame wanted: as `EffectFrameIn` with `props` per effect (by index), the grade uniforms (no grade
 * pass without), in bitmap mode a new picture (transferred; frames without one reuse the last; made with
 * `createImageBitmap(el, {premultiplyAlpha: 'none'})`, since WebGL uploads a bitmap as it was made and a premultiplied
 * one would come out darker where it is see-through), in video mode how the
 * video moves: seek to `seek` seconds, play at `rate` or stay paused. Paused, the host draws once the video has the
 * frame; playing, it draws each new video frame with the latest values.
 */
export interface HostFrame {
  type: 'ovs:host-frame'
  frame: number
  time: number
  sourceFrame: number
  props: Record<string, unknown>[]
  grade?: HostGrade
  /** The points of the LUT the grade names, once per LUT and host (grade-gl.ts `lutPixels`). */
  lut?: { name: string; size: number; width: number; height: number; data: Uint8Array }
  bitmap?: ImageBitmap
  clock?: { seek?: number; rate: number; play: boolean }
}

/**
 * Host → studio: its pages have answered (failed ones too); frames are drawn from now on. `forms`: what each effect
 * turned out to be, by index (a free-form page keeps a frame of its own, which may hold a WebGL context: the studio
 * counts them toward its context budget).
 */
export interface HostReady {
  type: 'ovs:host-ready'
  forms?: ('pending' | 'shader' | 'free' | 'failed')[]
}

/**
 * Host → studio: a frame is shown; `picture` is the source picture's own size (for the effect crop); in video mode
 * `mediaTime` is where the video is (its `currentTime` once drawn), so the studio keeps it to the clock as it keeps the
 * clip's own element (a video that started late, or stalled, runs behind).
 */
export interface HostDrawn {
  type: 'ovs:host-drawn'
  frame: number
  time: number
  picture: { w: number; h: number }
  mediaTime?: number
}

/** Host → studio, once per failure: `effect` the index of the failing effect (it shows its input), null the host. */
export interface HostError {
  type: 'ovs:host-error'
  effect: number | null
  message: string
}

export type StudioToHost = HostInit | HostFrame
export type HostToStudio = HostReady | HostDrawn | HostError

/** The GLSL type of a setting's uniform: number → float, toggle → bool, colour → vec3 (0..1), choice → int (index). */
export type UniformType = 'float' | 'bool' | 'vec3' | 'int'

const UNIFORM_TYPE: Record<SettingSpec['kind'], UniformType> = {
  number: 'float',
  toggle: 'bool',
  color: 'vec3',
  choice: 'int',
}

/**
 * What the host puts before a shader-form page's GLSL: the version, the precision, the picture (`ovs_input`, read at
 * `ovs_uv`, (0,0) its top left), `ovs_size` in pixels, `ovs_scale` (drawn pixels per project pixel: a length given in
 * project pixels is that many times as many pixels here), `ovs_picture` (where the clip's own picture lies, in `ovs_uv`:
 * x, y, width, height; (0, 0, 1, 1) when it fills the frame), `ovs_time` in seconds, `ovs_frame`, the output `ovs_color`
 * (straight alpha) and one uniform per setting. It ends with a new line; a compile error's line number minus the
 * prelude's line count (`shaderPrelude(specs).split('\n').length - 1`) is the page's own line. The header has checked
 * the names (no GLSL word, no `gl_`, no `ovs_`), so every setting is declared as it is.
 */
export function shaderPrelude(specs: readonly SettingSpec[]): string {
  return [
    '#version 300 es',
    'precision highp float;',
    'precision highp int;',
    'precision highp sampler2D;',
    'uniform sampler2D ovs_input;',
    'uniform vec2 ovs_size;',
    'uniform float ovs_scale;',
    'uniform vec4 ovs_picture;',
    'uniform float ovs_time;',
    'uniform float ovs_frame;',
    'in vec2 ovs_uv;',
    'out vec4 ovs_color;',
    ...specs.map((s) => `uniform ${UNIFORM_TYPE[s.kind]} ${s.name};`),
    '',
  ].join('\n')
}

export interface UniformValue {
  name: string
  type: UniformType
  value: number | boolean | [number, number, number]
}

const rgb = (hex: string): [number, number, number] | null =>
  /^#[0-9A-Fa-f]{6}$/.test(hex) ? [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255) as [number, number, number] : null

/**
 * Each setting's uniform value from `props` (a frame's props): the prop when it is of the setting's kind, else the
 * header's default. Colours become 0..1 RGB, a choice its option's index.
 */
export function uniformValues(specs: readonly SettingSpec[], props: Record<string, unknown>): UniformValue[] {
  return specs.map((s): UniformValue => {
    const own = Object.prototype.hasOwnProperty.call(props, s.name) ? props[s.name] : undefined
    switch (s.kind) {
      case 'number': {
        const v = typeof own === 'number' && Number.isFinite(own) ? own : s.default
        return { name: s.name, type: 'float', value: v }
      }
      case 'toggle':
        return { name: s.name, type: 'bool', value: typeof own === 'boolean' ? own : s.default }
      case 'color':
        return { name: s.name, type: 'vec3', value: (typeof own === 'string' && rgb(own)) || rgb(s.default) || [0, 0, 0] }
      case 'choice': {
        const i = typeof own === 'string' ? s.options.indexOf(own) : -1
        return { name: s.name, type: 'int', value: i >= 0 ? i : Math.max(0, s.options.indexOf(s.default)) }
      }
    }
  })
}

/**
 * The seed of `Math.random` at a frame: the scene runtime's seed mixed with the frame number (murmur3's finaliser), so
 * a page draws the same random values at a frame whatever frames came before, and neighbouring frames differ.
 */
export function frameSeed(frame: number): number {
  let h = (0x0f5cea7e ^ Math.imul(Math.round(frame) | 0, 0x9e3779b1)) >>> 0
  h = Math.imul(h ^ (h >>> 16), 0x85ebca6b)
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35)
  return (h ^ (h >>> 16)) >>> 0
}
