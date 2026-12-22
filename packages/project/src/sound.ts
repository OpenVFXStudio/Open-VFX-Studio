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

/** A clip's own sound settings (`Clip.sound`): where it is in the stereo picture, three bands, the voice tools, and how
 *  much of it is exchanged for what a model made of it without its noise (`clean`; `oneVoice`: of the main voice alone,
 *  absent: of everyone who speaks). Each absent (0) one leaves the sound as it is. */
export type ClipSound = { pan?: number; low?: number; mid?: number; high?: number; even?: number; clarity?: number; denoise?: number; clean?: number; oneVoice?: true }

/** A band of the clip's tone: decibels, least and most. */
export const BAND_DB = { min: -12, max: 12 } as const

/** What the tone of a clip is made of: everything but its pan, which is a strip (`mixStep`). */
export type Tone = Omit<ClipSound, 'pan'>
/** The settings that filters alone make: what a clip can hand on to another as it is (`clean` needs a model's work first). */
export const TONE_FIELDS = ['low', 'mid', 'high', 'even', 'clarity', 'denoise'] as const

/** The tone settings that change something, or undefined when none does. */
export function toneOf(sound: ClipSound | undefined): Tone | undefined {
  const set = [...TONE_FIELDS, ...(sound?.clean ? (['clean', 'oneVoice'] as const) : [])].filter((k) => sound?.[k])
  return set.length > 0 ? (Object.fromEntries(set.map((k) => [k, sound![k]])) as Tone) : undefined
}

/** What is left of a tone without the noise tools ("before", one press in the Sound tab). */
export function withoutNoise(tone: Tone | undefined): Tone | undefined {
  const { denoise: _, clean: _c, oneVoice: _o, ...rest } = tone ?? {}
  return toneOf(rest)
}

/** The clip's settings with `patch` in: a 0, false or null takes one off, and with none left there is no block. */
export function withSound(sound: ClipSound | undefined, patch: Record<string, unknown>): Record<string, unknown> | undefined {
  const next = Object.fromEntries(Object.entries({ ...sound, ...patch }).filter(([, v]: [string, unknown]) => v !== null && v !== 0 && v !== false))
  return Object.keys(next).length > 0 ? next : undefined
}

/** Ducking: a track (music) that steps back while others speak: by how many decibels, how many seconds it takes to go
 *  down and to come back, and for which tracks (absent: every other track with sound that does not step back itself). */
export type Duck = { by: number; fade: number; under?: string[] }
export const DUCK_BY = { min: 1, max: 40 } as const
export const DUCK_FADE = { min: 0.05, max: 3 } as const
export const DUCK_FIRST: Duck = { by: 12, fade: 0.5 }

/** A ducked track a sound passes: frame `f` of the root timeline is frame `f - shift` of that track's sequence. */
export type DuckRef = { sequence: string; track: string; shift: number }
/** What a ducked track does along its sequence: [frame, decibels] points, 0 outside them. The core works them out from
 *  the speech (ovs-render duck.rs), once for the preview, the render and the timeline. */
export type DuckPoints = readonly (readonly [number, number])[]

/** How many decibels a line of points adds at `frame` (0 or less). */
export function duckDb(points: DuckPoints, frame: number): number {
  let lo = 0
  let hi = points.length
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    if (points[mid]![0] <= frame) lo = mid + 1
    else hi = mid
  }
  const a = points[lo - 1]
  const b = points[lo]
  if (!a || !b) return 0
  return a[1] + ((b[1] - a[1]) * (frame - a[0])) / (b[0] - a[0])
}

/** What all the ducked tracks a sound passes add at `frame` of the root timeline. */
export function ducksDb(refs: readonly DuckRef[] | undefined, points: (sequence: string, track: string) => DuckPoints | undefined, frame: number): number {
  return (refs ?? []).reduce((db, r) => db + duckDb(points(r.sequence, r.track) ?? [], frame - r.shift), 0)
}

/** The loudness an export can be made to (LUFS), the one it is at first (YouTube's), and the highest peak it is left (dB). */
export const LOUDNESS = { min: -36, max: -9, first: -14, peak: -1 } as const
/** The loudness the export gets, null for the mix's own. */
export const exportLoudness = (settings: { loudnessLufs: number; asMixed?: true | undefined }): number | null => (settings.asMixed ? null : settings.loudnessLufs)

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
