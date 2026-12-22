// Keyframed numbers: the value of a number that changes over time, at a frame.
//
// A keyframable number is a plain number or `{ keys }`. The arithmetic below is a contract: the Rust evaluator
// (`ovs-project` keys.rs) repeats it operation for operation, and both are pinned by conformance/keys/scalar.json.
// Pure: no imports. See the stage 1 spec in Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design).

export type Ease = 'linear' | 'hold' | 'in' | 'out' | 'inOut' | 'bezier'
/** A handle of a `bezier` segment: `x` is the share (0..1) of the segment it reaches over from its key, `v` how far
 *  above its key's value its end lies, in the value's own unit. */
export type Handle = { x: number; v: number }
/** `out` shapes the segment that starts at this key (read when its `ease` is `bezier`), `in` the one that ends here
 *  (read when the key before has `bezier`). An absent handle is `FLAT_HANDLE`. */
export type Key = { f: number; v: number; ease?: Ease; in?: Handle; out?: Handle }
export type Keyed = number | { keys: Key[] }

export function isKeyed(k: Keyed): k is { keys: Key[] } {
  return typeof k !== 'number'
}

export const FLAT_HANDLE: Handle = { x: 1 / 3, v: 0 }

/** How often the curve's place is halved: 2^-40 of a segment. Part of the contract with Rust. */
const HALVINGS = 40

/** A `bezier` segment's value at the share `t` (0..1) of its time. The curve runs from (0, v0) over the ends of the two
 *  handles to (1, v1); its time never runs back since both handles stay inside the segment. */
function curveValue(k0: Key, k1: Key, t: number): number {
  if (t === 0) return k0.v
  const o = k0.out ?? FLAT_HANDLE
  const i = k1.in ?? FLAT_HANDLE
  const x1 = o.x
  const x2 = 1 - i.x
  let lo = 0
  let hi = 1
  for (let n = 0; n < HALVINGS; n++) {
    const s = (lo + hi) / 2
    const u = 1 - s
    if (3 * u * u * s * x1 + 3 * u * s * s * x2 + s * s * s < t) lo = s
    else hi = s
  }
  const s = (lo + hi) / 2
  const u = 1 - s
  return k0.v + (k1.v - k0.v) * (3 * u * s * s + s * s * s) + 3 * u * u * s * o.v + 3 * u * s * s * i.v
}

/** The eased fraction for t in 0..1. Cubic polynomials only (+ - * /), so every language gets the same doubles. A
 *  `bezier` segment is not a fraction of its change (`valueAt` works it out from its handles); it counts as linear here. */
export function easeAt(e: Ease, t: number): number {
  const u = 1 - t
  switch (e) {
    case 'linear':
    case 'bezier':
      return t
    case 'hold':
      return 0
    case 'in':
      return t * t * t
    case 'out':
      return 1 - u * u * u
    case 'inOut':
      return t < 0.5 ? 4 * t * t * t : 1 - 4 * u * u * u
  }
}

/** Keys are assumed sorted by `f` with distinct frames. `f` may be fractional. Outside the keys the end value holds. */
export function valueAt(k: Keyed, f: number): number {
  if (!isKeyed(k)) return k
  const keys = k.keys
  const first = keys[0]
  const last = keys[keys.length - 1]
  if (first === undefined || last === undefined) return 0
  if (f < first.f) return first.v
  if (f >= last.f) return last.v
  let i = 0
  while (i + 1 < keys.length && (keys[i + 1] as Key).f <= f) i++
  const k0 = keys[i] as Key
  const k1 = keys[i + 1] as Key
  const t = (f - k0.f) / (k1.f - k0.f)
  if (k0.ease === 'bezier') return curveValue(k0, k1, t)
  return k0.v + (k1.v - k0.v) * easeAt(k0.ease ?? 'linear', t)
}

/** The number, or the first key's value: for places that have no frame. */
export function plainValue(k: Keyed): number {
  if (!isKeyed(k)) return k
  const first = k.keys[0]
  return first === undefined ? 0 : first.v
}

export function keyFrames(k: Keyed): number[] {
  return isKeyed(k) ? k.keys.map((x) => x.f) : []
}

/** A key at `f` gets the value `v` (keeping its ease); else one is inserted in order with no ease. A plain number becomes one key. */
export function setKeyAt(k: Keyed, f: number, v: number): Keyed {
  if (!isKeyed(k)) return { keys: [{ f, v }] }
  const keys = k.keys.map((x) => ({ ...x }))
  const at = keys.findIndex((x) => x.f === f)
  if (at >= 0) {
    ;(keys[at] as Key).v = v
    return { keys }
  }
  let i = keys.findIndex((x) => x.f > f)
  if (i < 0) i = keys.length
  keys.splice(i, 0, { f, v })
  return { keys }
}

/** The key at `f` is removed; the last key removed leaves that key's value as a plain number. */
export function removeKeyAt(k: Keyed, f: number): Keyed {
  if (!isKeyed(k)) return k
  const at = k.keys.findIndex((x) => x.f === f)
  if (at < 0) return k
  if (k.keys.length === 1) return (k.keys[0] as Key).v
  return { keys: k.keys.filter((_, i) => i !== at).map((x) => ({ ...x })) }
}

// ---------------------------------------------------------------------------------------------------------------
// Curves by name, and keys put on a curve (pro editor, stage 5). Only the studio and the tools use these; the render
// and the preview read what they write through `valueAt`.

/** The curves a person or an agent picks by name: the old eases, and three that write handles. */
export const CURVES = ['linear', 'hold', 'in', 'out', 'inOut', 'smooth', 'snappy', 'overshoot'] as const
export type Curve = (typeof CURVES)[number]

/** The named curves' handles: how far each reaches, and the `in` handle's height as a share of the segment's change.
 *  The Rust `NAMED_CURVES`. */
export const NAMED_CURVES = {
  smooth: { out: 0.42, in: 0.42, rise: 0 },
  snappy: { out: 0.1, in: 0.9, rise: 0 },
  overshoot: { out: 0.3, in: 0.6, rise: 0.5 },
} as const

const isNamed = (c: Curve): c is keyof typeof NAMED_CURVES => c in NAMED_CURVES

function without(k: Key, field: 'in' | 'out' | 'ease'): Key {
  const { [field]: _gone, ...rest } = k
  return rest
}

/** The segment that starts at key `i` drawn as `curve`: its ease and its two handles. The last key starts none. */
export function withCurve(k: Keyed, i: number, curve: Curve): Keyed {
  if (!isKeyed(k)) return k
  const a = k.keys[i]
  const b = k.keys[i + 1]
  if (a === undefined || b === undefined) return k
  const keys = k.keys.map((x) => ({ ...x }))
  if (isNamed(curve)) {
    const c = NAMED_CURVES[curve]
    keys[i] = { ...a, ease: 'bezier', out: { x: c.out, v: 0 } }
    keys[i + 1] = { ...b, in: { x: c.in, v: c.rise === 0 ? 0 : (b.v - a.v) * c.rise } }
  } else {
    const plain = without(without(a, 'out'), 'ease')
    keys[i] = curve === 'linear' ? plain : { ...plain, ease: curve }
    keys[i + 1] = without(b, 'in')
  }
  return { keys }
}

const near = (a: number, b: number, unit: number): boolean => Math.abs(a - b) <= 1e-6 * Math.max(1, Math.abs(unit))

/** The name of the segment that starts at key `i`, `custom` for a curve that has none, null for no segment. */
export function curveAt(k: Keyed, i: number): Curve | 'custom' | null {
  if (!isKeyed(k)) return null
  const a = k.keys[i]
  const b = k.keys[i + 1]
  if (a === undefined || b === undefined) return null
  if (a.ease !== 'bezier') return a.ease ?? 'linear'
  const o = a.out ?? FLAT_HANDLE
  const n = b.in ?? FLAT_HANDLE
  const d = b.v - a.v
  for (const [name, c] of Object.entries(NAMED_CURVES) as [keyof typeof NAMED_CURVES, { out: number; in: number; rise: number }][])
    if (near(o.x, c.out, 1) && near(n.x, c.in, 1) && near(o.v, 0, d) && near(n.v, d * c.rise, d)) return name
  return 'custom'
}

/** The two handles that draw the segment from `a` to `b` as it is now, whatever its ease: exact for all but `inOut`
 *  (two curves in one; the closest single one) and `hold` (no curve is: null). */
export function handlesOf(a: Key, b: Key): { out: Handle; in: Handle } | null {
  const d = b.v - a.v
  switch (a.ease ?? 'linear') {
    case 'bezier':
      return { out: a.out ?? FLAT_HANDLE, in: b.in ?? FLAT_HANDLE }
    case 'linear':
      return { out: { x: 1 / 3, v: d / 3 }, in: { x: 1 / 3, v: -d / 3 } }
    case 'in':
      return { out: { x: 1 / 3, v: 0 }, in: { x: 1 / 3, v: -d } }
    case 'out':
      return { out: { x: 1 / 3, v: d }, in: { x: 1 / 3, v: 0 } }
    case 'inOut':
      return { out: { x: 0.65, v: 0 }, in: { x: 0.65, v: 0 } }
    case 'hold':
      return null
  }
}

/** A key added at frame `f` (a whole number) with the value the keys have there, the motion left as it is: a curved
 *  segment is cut in two at that place, a held or straight one goes on as it was. */
export function addKeyAt(k: Keyed, f: number): Keyed {
  if (!isKeyed(k)) return { keys: [{ f, v: k }] }
  if (k.keys.some((x) => x.f === f)) return k
  const i = k.keys.findIndex((x) => x.f > f) - 1
  const a = k.keys[i]
  const b = k.keys[i + 1]
  const v = valueAt(k, f)
  if (a === undefined || b === undefined) return setKeyAt(k, f, v)
  const ease = a.ease ?? 'linear'
  if (ease === 'linear' || ease === 'hold') {
    const keys = k.keys.map((x) => ({ ...x }))
    keys.splice(i + 1, 0, a.ease === undefined ? { f, v } : { f, v, ease: a.ease })
    return { keys }
  }
  const h = handlesOf(a, b) as { out: Handle; in: Handle }
  const at = splitCurve({ ...a, ease: 'bezier', out: h.out }, { ...b, in: h.in }, f)
  return { keys: [...k.keys.slice(0, i), ...at, ...k.keys.slice(i + 2)].map((x) => ({ ...x })) }
}

/** A `bezier` segment cut at frame `f`: the three keys that draw the same curve (de Casteljau). */
function splitCurve(a: Key, b: Key, f: number): [Key, Key, Key] {
  const o = a.out as Handle
  const n = b.in as Handle
  const span = b.f - a.f
  const t = (f - a.f) / span
  const p = [[0, a.v], [o.x, a.v + o.v], [1 - n.x, b.v + n.v], [1, b.v]] as [number, number][]
  let lo = 0
  let hi = 1
  for (let k = 0; k < HALVINGS; k++) {
    const s = (lo + hi) / 2
    const u = 1 - s
    if (3 * u * u * s * p[1]![0] + 3 * u * s * s * p[2]![0] + s * s * s < t) lo = s
    else hi = s
  }
  const s = (lo + hi) / 2
  const mix = (g: [number, number], h: [number, number]): [number, number] => [g[0] + (h[0] - g[0]) * s, g[1] + (h[1] - g[1]) * s]
  const [ab, bc, cd] = [mix(p[0]!, p[1]!), mix(p[1]!, p[2]!), mix(p[2]!, p[3]!)]
  const [abc, bcd] = [mix(ab, bc), mix(bc, cd)]
  const mid = mix(abc, bcd)
  const share = (x: number): number => Math.min(1, Math.max(0, x))
  return [
    { ...a, out: { x: share(ab[0] / t), v: ab[1] - a.v } },
    { f, v: mid[1], ease: 'bezier', in: { x: share((t - abc[0]) / t), v: abc[1] - mid[1] }, out: { x: share((bcd[0] - t) / (1 - t)), v: bcd[1] - mid[1] } },
    { ...b, in: { x: share((1 - cd[0]) / (1 - t)), v: cd[1] - b.v } },
  ]
}
