// Keyframed numbers: the value of a number that changes over time, at a frame.
//
// A keyframable number is a plain number or `{ keys }`. The arithmetic below is a contract: the Rust evaluator
// (`ovs-project` keys.rs) repeats it operation for operation, and both are pinned by conformance/keys/scalar.json.
// Pure: no imports. See the stage 1 spec in Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design).

export type Ease = 'linear' | 'hold' | 'in' | 'out' | 'inOut'
export type Key = { f: number; v: number; ease?: Ease }
export type Keyed = number | { keys: Key[] }

export function isKeyed(k: Keyed): k is { keys: Key[] } {
  return typeof k !== 'number'
}

/** The eased fraction for t in 0..1. Cubic polynomials only (+ - * /), so every language gets the same doubles. */
export function easeAt(e: Ease, t: number): number {
  const u = 1 - t
  switch (e) {
    case 'linear':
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
