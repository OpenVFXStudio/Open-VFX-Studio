// The `ovs-effect:` header of an effect page (stage 3), in TypeScript: the same headers and the same refusals, word
// for word, as the Rust parser (`crates/ovs-project/src/effect_page.rs`, `parse_effect_header`). Both run every case of
// `conformance/effects/headers.json`, so they cannot drift; a change here is a change there and a case there.
// Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Calls made in this plan": Header; Task 5).
//
// The header is `<!-- ovs-effect: {json} -->` on the page's first line, `{title, about, settings: [...], alpha?, ko?:
// {title, about, labels}, i18n?: {<language>: the same}}`. Reading is in two passes as in Rust: first the shape (what serde refuses: a missing or
// mistyped field, an unknown kind; unknown fields are ignored), then the checks (`check_header`), in the same order.
// Where Rust's wording comes from serde, this one says the same thing in serde's words; the corpus pins those cases by
// the parts both share.

/** One setting of the header, flat as written (and as Rust's serde writes it back). */
export type SettingSpec =
  | { name: string; label?: string; kind: 'number'; min: number; max: number; default: number; step?: number }
  | { name: string; label?: string; kind: 'color'; default: string }
  | { name: string; label?: string; kind: 'toggle'; default: boolean }
  | { name: string; label?: string; kind: 'choice'; options: string[]; default: string }

export interface EffectHeader {
  title: string
  about: string
  settings: SettingSpec[]
  /** The page makes transparency of its own. */
  alpha: boolean
  /** Korean title, about and setting labels (by setting name). */
  ko?: Localized
  /** The same for any language, by its tag (`ja`, `zh-Hant`, `pt-BR`). */
  i18n?: Record<string, Localized>
}
export type Localized = { title: string; about: string; labels: Record<string, string> }

export type HeaderResult = { ok: true; header: EffectHeader } | { ok: false; error: string }

/** How the header is written, for refusals. */
export const HEADER_FORM = '<!-- ovs-effect: {"title": "...", "about": "...", "settings": [...]} -->'
/** How the header's part for one language (`ko`, and each of `i18n`) is written, for refusals. */
export const KO_FORM = '{"title": "...", "about": "...", "labels": {...}}'
export const I18N_FORM = `{"ja": ${KO_FORM}}`
/** The most languages `i18n` holds. */
export const MAX_LANGUAGES = 64
/** The most settings a header lists, and the most options a choice has. */
export const MAX_SETTINGS = 64
export const MAX_OPTIONS = 64
/** The longest title (characters), in any language. */
export const MAX_TITLE = 80
/** The longest about and setting label (characters), in any language. */
export const MAX_TEXT = 400

/**
 * The words of GLSL ES 3.00 (keywords, reserved words, built-in types and functions) and `main`: a setting becomes a
 * uniform of its name in a shader-form page, so none of these may be one. Rust `GLSL_WORDS`, the same list.
 */
export const GLSL_WORDS: ReadonlySet<string> = new Set([
  // keywords and types
  'const', 'uniform', 'layout', 'centroid', 'flat', 'smooth', 'break', 'continue', 'do', 'for', 'while',
  'switch', 'case', 'default', 'if', 'else', 'in', 'out', 'inout', 'float', 'int', 'void', 'bool', 'true',
  'false', 'invariant', 'discard', 'return', 'mat2', 'mat3', 'mat4', 'mat2x2', 'mat2x3', 'mat2x4', 'mat3x2',
  'mat3x3', 'mat3x4', 'mat4x2', 'mat4x3', 'mat4x4', 'vec2', 'vec3', 'vec4', 'ivec2', 'ivec3', 'ivec4', 'bvec2',
  'bvec3', 'bvec4', 'uint', 'uvec2', 'uvec3', 'uvec4', 'lowp', 'mediump', 'highp', 'precision', 'sampler2D',
  'sampler3D', 'samplerCube', 'sampler2DShadow', 'samplerCubeShadow', 'sampler2DArray', 'sampler2DArrayShadow',
  'isampler2D', 'isampler3D', 'isamplerCube', 'isampler2DArray', 'usampler2D', 'usampler3D', 'usamplerCube',
  'usampler2DArray', 'struct',
  // reserved for later versions
  'attribute', 'varying', 'coherent', 'volatile', 'restrict', 'readonly', 'writeonly', 'resource', 'atomic_uint',
  'noperspective', 'patch', 'sample', 'subroutine', 'common', 'partition', 'active', 'asm', 'class', 'union',
  'enum', 'typedef', 'template', 'this', 'goto', 'inline', 'noinline', 'public', 'static', 'extern', 'external',
  'interface', 'long', 'short', 'double', 'half', 'fixed', 'unsigned', 'superp', 'input', 'output', 'hvec2',
  'hvec3', 'hvec4', 'dvec2', 'dvec3', 'dvec4', 'fvec2', 'fvec3', 'fvec4', 'sampler3DRect', 'filter', 'image1D',
  'image2D', 'image3D', 'imageCube', 'iimage1D', 'iimage2D', 'iimage3D', 'iimageCube', 'uimage1D', 'uimage2D',
  'uimage3D', 'uimageCube', 'image1DArray', 'image2DArray', 'iimage1DArray', 'iimage2DArray', 'uimage1DArray',
  'uimage2DArray', 'image1DShadow', 'image2DShadow', 'image1DArrayShadow', 'image2DArrayShadow', 'imageBuffer',
  'iimageBuffer', 'uimageBuffer', 'sampler1D', 'sampler1DShadow', 'sampler1DArray', 'sampler1DArrayShadow',
  'isampler1D', 'isampler1DArray', 'usampler1D', 'usampler1DArray', 'sampler2DRect', 'sampler2DRectShadow',
  'isampler2DRect', 'usampler2DRect', 'samplerBuffer', 'isamplerBuffer', 'usamplerBuffer', 'sampler2DMS',
  'isampler2DMS', 'usampler2DMS', 'sampler2DMSArray', 'isampler2DMSArray', 'usampler2DMSArray', 'sizeof', 'cast',
  'namespace', 'using',
  // built-in functions
  'radians', 'degrees', 'sin', 'cos', 'tan', 'asin', 'acos', 'atan', 'sinh', 'cosh', 'tanh', 'asinh', 'acosh',
  'atanh', 'pow', 'exp', 'log', 'exp2', 'log2', 'sqrt', 'inversesqrt', 'abs', 'sign', 'floor', 'trunc', 'round',
  'roundEven', 'ceil', 'fract', 'mod', 'modf', 'min', 'max', 'clamp', 'mix', 'step', 'smoothstep', 'isnan',
  'isinf', 'floatBitsToInt', 'floatBitsToUint', 'intBitsToFloat', 'uintBitsToFloat', 'packSnorm2x16',
  'unpackSnorm2x16', 'packUnorm2x16', 'unpackUnorm2x16', 'packHalf2x16', 'unpackHalf2x16', 'length', 'distance',
  'dot', 'cross', 'normalize', 'faceforward', 'reflect', 'refract', 'matrixCompMult', 'outerProduct', 'transpose',
  'determinant', 'inverse', 'lessThan', 'lessThanEqual', 'greaterThan', 'greaterThanEqual', 'equal', 'notEqual',
  'any', 'all', 'not', 'textureSize', 'texture', 'textureProj', 'textureLod', 'textureOffset', 'texelFetch',
  'texelFetchOffset', 'textureProjOffset', 'textureLodOffset', 'textureProjLod', 'textureProjLodOffset',
  'textureGrad', 'textureGradOffset', 'textureProjGrad', 'textureProjGradOffset', 'dFdx', 'dFdy', 'fwidth',
  // the shader's entry point
  'main',
])

const RESERVED_SETTING_NAMES = new Set(['__proto__', 'constructor', 'prototype'])

/** Why `name` cannot name a setting, or null. Rust `setting_name_issue` (schema.rs); TS `settingName` (schema.ts). */
function settingNameIssue(name: string): string | null {
  if (!/^[A-Za-z_][A-Za-z0-9_]{0,39}$/.test(name)) {
    return 'setting names are 1-40 characters of A-Z a-z 0-9 _ and do not start with a digit'
  }
  if (name.startsWith('ovs_')) return 'setting names starting ovs_ are reserved'
  if (RESERVED_SETTING_NAMES.has(name)) return 'setting names __proto__, constructor and prototype are reserved'
  return null
}

/** Why GLSL cannot take `name` as a uniform's name, or null. Rust `glsl_name_issue`. */
function glslNameIssue(name: string): string | null {
  if (GLSL_WORDS.has(name)) {
    return `${name} is a GLSL word: the shader gets a uniform of each setting's name; choose another name`
  }
  if (name.startsWith('gl_') || name.startsWith('GL_')) {
    return `${name}: GLSL keeps names starting gl_ and GL_ for itself; choose another name`
  }
  if (name.includes('__')) return `${name}: GLSL keeps names with __ for itself; choose another name`
  return null
}

/** A string as Rust's `{:?}` writes it: in double quotes, `"` `\` and control characters escaped. */
export function debugStr(s: string): string {
  let out = '"'
  for (const ch of s) {
    const c = ch.codePointAt(0)!
    if (ch === '"' || ch === '\\') out += '\\' + ch
    else if (ch === '\n') out += '\\n'
    else if (ch === '\r') out += '\\r'
    else if (ch === '\t') out += '\\t'
    else if (ch === '\0') out += '\\0'
    else if (c < 0x20 || (c >= 0x7f && c <= 0x9f)) out += `\\u{${c.toString(16)}}`
    else out += ch
  }
  return out + '"'
}

/** A number in messages: JS's own `String(v)` (`1e+21`, `1e-7`); Rust `js()` writes the same. */
const js = (v: number) => String(v)

/**
 * Rust's whitespace (the Unicode White_Space property). JS's `trim` differs: it takes U+FEFF and leaves U+0085.
 * Everywhere the Rust parser trims, this does.
 */
const WS = '\\t\\n\\v\\f\\r \\u0085\\u00A0\\u1680\\u2000-\\u200A\\u2028\\u2029\\u202F\\u205F\\u3000'
const LEADING_WS = new RegExp(`^[${WS}]+`)
const TRAILING_WS = new RegExp(`[${WS}]+$`)
export const rustTrimStart = (s: string) => s.replace(LEADING_WS, '')
export const rustTrim = (s: string) => rustTrimStart(s).replace(TRAILING_WS, '')

/** True when JS takes `key` for an array index (Rust `is_array_index`): objects list those keys first. */
const isArrayIndex = (key: string) => /^(0|[1-9][0-9]*)$/.test(key) && Number(key) <= 4294967294
/** Characters, as Rust counts them (code points, not UTF-16 units). */
const chars = (s: string) => [...s].length
const isHexColor = (s: string) => /^#[0-9A-Fa-f]{6}$/.test(s)
const quoted = (options: string[]) => options.map(debugStr).join(', ')

// ---- the shape (serde's part) ---------------------------------------------------------------------------------

class Shape extends Error {}

/** A JSON value as serde names it in "invalid type" messages. */
function unexpected(v: unknown): string {
  if (v === null) return 'null'
  if (Array.isArray(v)) return 'sequence'
  if (typeof v === 'object') return 'map'
  if (typeof v === 'string') return `string ${JSON.stringify(v)}`
  if (typeof v === 'boolean') return `boolean \`${v}\``
  if (typeof v === 'number') return Number.isInteger(v) ? `integer \`${v}\`` : `floating point \`${v}\``
  return String(v)
}
const invalid = (v: unknown, expected: string) => new Shape(`invalid type: ${unexpected(v)}, expected ${expected}`)
type Obj = Record<string, unknown>
const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v)
const has = (o: Obj, k: string) => Object.prototype.hasOwnProperty.call(o, k)

function required(o: Obj, k: string): unknown {
  if (!has(o, k)) throw new Shape(`missing field \`${k}\``)
  return o[k]
}
function str(v: unknown): string {
  if (typeof v !== 'string') throw invalid(v, 'a string')
  return v
}
function bool(v: unknown): boolean {
  if (typeof v !== 'boolean') throw invalid(v, 'a boolean')
  return v
}
function f64(v: unknown): number {
  if (typeof v !== 'number') throw invalid(v, 'f64')
  // JSON.parse reads 1e400 as Infinity; serde_json refuses it.
  if (!Number.isFinite(v)) throw new Shape('number out of range')
  return v
}
function strings(v: unknown): string[] {
  if (!Array.isArray(v)) throw invalid(v, 'a sequence')
  return v.map(str)
}
/** An `Option` field: absent or null is none. */
function opt<T>(o: Obj, k: string, read: (v: unknown) => T): T | undefined {
  return has(o, k) && o[k] !== null ? read(o[k]) : undefined
}

const KINDS = ['number', 'color', 'toggle', 'choice'] as const

function readSetting(v: unknown): SettingSpec {
  if (!isObj(v)) throw invalid(v, 'struct SettingSpec')
  const name = str(required(v, 'name'))
  const label = opt(v, 'label', str)
  const kind = required(v, 'kind')
  if (typeof kind !== 'string') throw invalid(kind, 'variant identifier')
  const base = label === undefined ? { name } : { name, label }
  switch (kind) {
    case 'number': {
      const min = f64(required(v, 'min'))
      const max = f64(required(v, 'max'))
      const def = f64(required(v, 'default'))
      const step = opt(v, 'step', f64)
      return { ...base, kind, min, max, default: def, ...(step === undefined ? {} : { step }) }
    }
    case 'color':
      return { ...base, kind, default: str(required(v, 'default')) }
    case 'toggle':
      return { ...base, kind, default: bool(required(v, 'default')) }
    case 'choice': {
      const options = strings(required(v, 'options'))
      return { ...base, kind, options, default: str(required(v, 'default')) }
    }
    default:
      throw new Shape(`unknown variant \`${kind}\`, expected one of ${KINDS.map((k) => `\`${k}\``).join(', ')}`)
  }
}

function readHeader(v: Obj): EffectHeader {
  const title = str(required(v, 'title'))
  const about = str(required(v, 'about'))
  let settings: SettingSpec[] = []
  if (has(v, 'settings')) {
    if (!Array.isArray(v.settings)) throw invalid(v.settings, 'a sequence')
    settings = v.settings.map(readSetting)
  }
  const alpha = has(v, 'alpha') ? bool(v.alpha) : false
  const h: EffectHeader = { title, about, settings, alpha }
  if (has(v, 'ko') && v.ko !== null) h.ko = readLocalized(v.ko as Obj)
  if (has(v, 'i18n') && v.i18n !== null) h.i18n = Object.fromEntries(Object.entries(v.i18n as Obj).map(([tag, l]) => [tag, readLocalized(l as Obj)]))
  return h
}

function readLocalized(l: Obj): Localized {
  const title = str(required(l, 'title'))
  const about = str(required(l, 'about'))
  let labels: Record<string, string> = {}
  if (has(l, 'labels')) {
    if (!isObj(l.labels)) throw invalid(l.labels, 'a map')
    // Own keys as plain data (a label named __proto__ stays a key, refused below as naming no setting).
    labels = Object.fromEntries(Object.entries(l.labels).map(([k, x]) => [k, str(x)]))
  }
  return { title, about, labels }
}

/** The deepest nesting of arrays and objects serde_json reads (its limit of 128 refuses the 128th level). */
export const MAX_JSON_DEPTH = 127

const LONE_SURROGATE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/

/**
 * What JSON.parse takes and serde_json refuses, anywhere in the value (unknown fields too, as serde_json reads the
 * whole text first): numbers out of range (JSON.parse makes them Infinity) and strings with a lone surrogate escape.
 */
function jsonIssue(v: unknown, depth = 1): string | null {
  if (typeof v === 'object' && v !== null && depth > MAX_JSON_DEPTH) return 'recursion limit exceeded'
  if (typeof v === 'number') return Number.isFinite(v) ? null : 'number out of range'
  if (typeof v === 'string') return LONE_SURROGATE.test(v) ? 'lone surrogate in a string' : null
  if (Array.isArray(v)) {
    for (const x of v) {
      const e = jsonIssue(x, depth + 1)
      if (e) return e
    }
  } else if (isObj(v)) {
    for (const [k, x] of Object.entries(v)) {
      const e = jsonIssue(k) ?? jsonIssue(x, depth + 1)
      if (e) return e
    }
  }
  return null
}

// ---- the checks (Rust `check_header`, in its order) -------------------------------------------------------------

function checkTitle(title: string, what: string): string | null {
  if (rustTrim(title) === '') return `the effect header's ${what} is empty`
  if (chars(title) > MAX_TITLE) return `the effect header's ${what} is longer than ${MAX_TITLE} characters`
  return null
}

function checkText(text: string, what: string): string | null {
  return chars(text) > MAX_TEXT ? `the effect header's ${what} is longer than ${MAX_TEXT} characters` : null
}

function checkHeader(h: EffectHeader): string | null {
  const head = checkTitle(h.title, 'title') ?? checkText(h.about, 'about')
  if (head) return head
  if (h.settings.length > MAX_SETTINGS) {
    return `the effect header lists ${h.settings.length} settings; at most ${MAX_SETTINGS}`
  }
  const names = new Set<string>()
  for (const [i, s] of h.settings.entries()) {
    const name = s.name
    const issue = settingNameIssue(name) ?? glslNameIssue(name)
    if (issue) return `setting ${i} (${debugStr(name)}): ${issue}`
    if (s.label !== undefined) {
      const e = checkText(s.label, `label of setting ${debugStr(name)}`)
      if (e) return e
    }
    if (names.has(name)) return `setting ${debugStr(name)} is listed twice: setting names are unique`
    names.add(name)
    const at = `setting ${debugStr(name)}`
    switch (s.kind) {
      case 'number': {
        if (![s.min, s.max, s.default, s.step ?? 1].every(Number.isFinite)) return `${at}: its numbers must be finite`
        if (s.min > s.max) return `${at}: min ${js(s.min)} is more than max ${js(s.max)}`
        if (s.default < s.min || s.default > s.max) {
          return `${at}: default ${js(s.default)} is outside ${js(s.min)}..${js(s.max)}`
        }
        if (s.step !== undefined && s.step <= 0) return `${at}: step must be more than 0`
        break
      }
      case 'color':
        if (!isHexColor(s.default)) return `${at}: default ${debugStr(s.default)} is not a colour #rrggbb`
        break
      case 'toggle':
        break
      case 'choice': {
        if (s.options.length === 0) return `${at}: options must list at least one choice`
        if (s.options.length > MAX_OPTIONS) return `${at}: ${s.options.length} options; at most ${MAX_OPTIONS}`
        const seen = new Set<string>()
        const twice = s.options.find((o) => (seen.has(o) ? true : (seen.add(o), false)))
        if (twice !== undefined) return `${at}: option ${debugStr(twice)} is listed twice: options are unique`
        if (!s.options.includes(s.default)) {
          return `${at}: default ${debugStr(s.default)} is not one of its options (${quoted(s.options)})`
        }
        break
      }
    }
  }
  if (h.ko) {
    const e = checkLocalized(h.ko, 'Korean', names)
    if (e) return e
  }
  const languages = Object.entries(h.i18n ?? {})
  if (languages.length > MAX_LANGUAGES) return `the effect header's i18n lists ${languages.length} languages; at most ${MAX_LANGUAGES}`
  // Every tag before any words; index-like ones first, as JS lists them (Rust does the same).
  for (const [tag] of languages) if (!LANGUAGE_TAG.test(tag)) return `${debugStr(tag)} in the effect header's i18n is no language tag: ja, de, zh-Hant, pt-BR`
  for (const [tag, l] of languages) {
    const e = checkLocalized(l, tag, names)
    if (e) return e
  }
  return null
}

const LANGUAGE_TAG = /^[a-z]{2,3}(-[A-Za-z0-9]{2,8}){0,3}$/

/** What the header says in one language: `what` is `Korean` for `ko`, else the language's tag. */
function checkLocalized(l: Localized, what: string, names: ReadonlySet<string>): string | null {
  const head = checkTitle(l.title, `${what} title`) ?? checkText(l.about, `${what} about`)
  if (head) return head
  // JS lists array-index keys first, in number order; Rust refuses them first too, naming the smallest (they never
  // name a setting), so both name the same key. The other keys keep the text's order in both.
  const labels = Object.entries(l.labels)
  const index = labels.find(([k]) => isArrayIndex(k))
  if (index) return `the ${what} label ${debugStr(index[0])} names no setting of this effect`
  for (const [name, label] of labels) {
    const e = checkText(label, `${what} label of ${debugStr(name)}`)
    if (e) return e
  }
  const stray = labels.find(([name]) => !names.has(name))
  return stray ? `the ${what} label ${debugStr(stray[0])} names no setting of this effect` : null
}

/**
 * The header of an effect page from its first line. `text` may be the whole page: only its first line is read (byte
 * order marks and surrounding spaces ignored). A refusal's message names what is wrong.
 */
export function parseEffectHeader(text: string): HeaderResult {
  const fail = (error: string): HeaderResult => ({ ok: false, error })
  const line = rustTrim((text.split('\n')[0] ?? '').replace(/^﻿+/, ''))
  const firstLine = `the first line of an effect page is its header: ${HEADER_FORM}`
  if (!line.startsWith('<!--')) return fail(firstLine)
  const rest = rustTrimStart(line.slice(4))
  if (!rest.startsWith('ovs-effect:')) return fail(firstLine)
  const body = rest.slice('ovs-effect:'.length)
  if (!body.endsWith('-->')) return fail(`the effect header ends with --> on the page's first line: ${HEADER_FORM}`)
  let v: unknown
  try {
    v = JSON.parse(rustTrim(body.slice(0, -3)))
  } catch (e) {
    return fail(`the effect header is not JSON (${(e as Error).message}): ${HEADER_FORM}`)
  }
  const notJson = jsonIssue(v)
  if (notJson) return fail(`the effect header is not JSON (${notJson}): ${HEADER_FORM}`)
  if (!isObj(v)) return fail(`the effect header is a JSON object: ${HEADER_FORM}`)
  if (has(v, 'ko') && v.ko !== null && !isObj(v.ko)) return fail(`the effect header's ko is an object: ${KO_FORM}`)
  if (has(v, 'i18n') && v.i18n !== null && !(isObj(v.i18n) && Object.values(v.i18n).every(isObj))) return fail(`the effect header's i18n is an object by language: ${I18N_FORM}`)
  let h: EffectHeader
  try {
    h = readHeader(v)
  } catch (e) {
    if (e instanceof Shape) return fail(`the effect header: ${e.message}`)
    throw e
  }
  const issue = checkHeader(h)
  return issue ? fail(issue) : { ok: true, header: h }
}
