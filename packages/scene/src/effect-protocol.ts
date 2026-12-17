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

/** Host → page, once: which effect of the chain the page is, and the frame it draws (project size and rate). */
export interface EffectInit {
  type: 'ovs:fx-init'
  index: number
  w: number
  h: number
  fps: number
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

/**
 * Host → free-form page, per frame: `frame` timeline frames from the clip's first frame, `time = frame / fps`,
 * `sourceFrame` the clip's key time there, `props` every setting at that time (defaults filled in), `input` the
 * picture (transferred; the page closes it when the next one comes).
 */
export interface EffectFrameIn {
  type: 'ovs:fx-frame'
  index: number
  frame: number
  time: number
  sourceFrame: number
  props: Record<string, unknown>
  input: ImageBitmap
}

/** Page → host: the frame drawn, `ovs.output` as a bitmap (transferred). */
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
 * `ovs_uv`, (0,0) its top left), `ovs_size` in pixels, `ovs_time` in seconds, `ovs_frame`, the output `ovs_color`
 * (straight alpha) and one uniform per setting. It ends with a new line; a compile error's line number minus the
 * prelude's line count (`shaderPrelude(specs).split('\n').length - 1`) is the page's own line. The header has checked
 * the names (no GLSL word, no `gl_`, no `ovs_`), so every setting is declared as it is.
 */
export function shaderPrelude(specs: readonly SettingSpec[]): string {
  return [
    '#version 300 es',
    'precision highp float;',
    'uniform sampler2D ovs_input;',
    'uniform vec2 ovs_size;',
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
