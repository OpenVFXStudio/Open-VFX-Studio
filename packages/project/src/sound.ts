// How loud and where in the stereo picture a sound is: the strips it passes on its way out (its track, its sequence's
// master, and the track and master of every sequence it is nested in). Pure, no imports: schema.ts takes its limits from
// here, the preview and the render (ovs-project sound.rs) the same rules.

/** A fader: decibels, least and most. */
export const FADER_DB = { min: -60, max: 12 } as const

/** One strip a sound passes: only what it changes is written, and a strip that changes nothing is left out. */
export type MixStep = { volumeDb?: number; pan?: number }

/** Stereo in, stereo out: `left = m[0]*L + m[1]*R`, `right = m[2]*L + m[3]*R`. */
export type Matrix = [number, number, number, number]

/** As recorded. */
export const IDENTITY: Matrix = [1, 0, 0, 1]

/** The strip of a track or a master, or none when it changes nothing. */
export function mixStep(volumeDb: number | undefined, pan?: number): MixStep[] {
  if (!volumeDb && !pan) return []
  return [{ ...(volumeDb ? { volumeDb } : {}), ...(pan ? { pan } : {}) }]
}

/** The balance at `pan` (-1 left, 0 as recorded, 1 right): the side it moves away from is folded into the other at equal
 *  power, the other keeps all it had. The rule of the Web Audio StereoPannerNode for stereo. */
export function panMatrix(pan: number): Matrix {
  if (pan === 0) return [1, 0, 0, 1]
  if (pan < 0) {
    const a = ((pan + 1) * Math.PI) / 2
    return [1, Math.cos(a), 0, Math.sin(a)]
  }
  const a = (pan * Math.PI) / 2
  return [Math.cos(a), 0, Math.sin(a), 1]
}

/** What all the strips do together, from the first a sound passes to the last. */
export function mixMatrix(steps: readonly MixStep[] = []): Matrix {
  let [a, b, c, d]: Matrix = [1, 0, 0, 1]
  for (const s of steps) {
    const g = 10 ** ((s.volumeDb ?? 0) / 20)
    const [p, q, r, t] = panMatrix(s.pan ?? 0)
    ;[a, b, c, d] = [g * (p * a + q * c), g * (p * b + q * d), g * (r * a + t * c), g * (r * b + t * d)]
  }
  return [a, b, c, d]
}
