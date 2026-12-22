// A clip's chroma key as the filters take it: one place for the numbers behind range, edge and spill, for the preview's
// shader (apps/studio/src/preview/key.frag). The render's twin is crates/ovs-render/src/compose/key.rs.
import type { Chroma } from './schema.js'

/** What a new key starts from. */
export const CHROMA_DEFAULTS = { range: 0.4, edge: 0.2, spill: 0.5 } as const

/** `range` and `edge` at 1, as a distance between two colours (0..1, a pure green and a grey are about 0.35 apart). */
const REACH = 0.4

export type KeyNumbers = {
  /** The key colour's chroma (BT.601, limited range), 0..255. */
  u: number
  v: number
  similarity: number
  blend: number
  /** Which colour spills; null for a key that is neither green nor blue: there is nothing to take out. */
  spillOf: 'green' | 'blue' | null
  spill: number
}

export function keyNumbers(c: Chroma): KeyNumbers {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(c.color.slice(i, i + 2), 16)) as [number, number, number]
  return {
    // libavfilter/vf_chromakey.c RGB_TO_U, RGB_TO_V.
    u: ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128,
    v: ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128,
    similarity: Math.max(1e-5, c.range * REACH),
    blend: c.edge * REACH,
    spillOf: g > r && g >= b ? 'green' : b > r && b > g ? 'blue' : null,
    spill: c.spill,
  }
}
