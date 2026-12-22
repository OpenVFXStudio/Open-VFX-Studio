// What a video can be exported as and for (pro editor stage 6; the core's twin: crates/ovs-render compose/formats.rs and
// presets.rs): each format's file ending and choices, the places with a set shape, and what can be said of the size of
// the file before it is made.
import { formats } from '../i18n/format'

export type Format = 'h264' | 'h265' | 'prores' | 'gif' | 'wav' | 'm4a'
export type Quality = 'standard' | 'high' | 'small'
export const FORMATS: Format[] = ['h264', 'h265', 'prores', 'gif', 'wav', 'm4a']
export const EXT: Record<Format, string> = { h264: 'mp4', h265: 'mp4', prores: 'mov', gif: 'gif', wav: 'wav', m4a: 'm4a' }
export const hasPicture = (f: Format): boolean => f !== 'wav' && f !== 'm4a'
/** A WAV is always whole; every other format has three qualities. */
export const hasQuality = (f: Format): boolean => f !== 'wav'
export const takesAlpha = (f: Format): boolean => f === 'prores' || f === 'gif'

/** Where the video goes: the project's own size and shape, or a place that has its own. */
export type Place = 'project' | 'youtube' | 'shorts' | 'instagram'
export const PLACES: Place[] = ['project', 'youtube', 'shorts', 'instagram']
export const PLACE_SIZE: Record<Exclude<Place, 'project'>, [number, number]> = { youtube: [1920, 1080], shorts: [1080, 1920], instagram: [1080, 1350] }
export const PLACE_SHAPE: Record<Exclude<Place, 'project'>, string> = { youtube: '16:9', shorts: '9:16', instagram: '4:5' }

/** Where the project's picture does not fill the place's shape: bars at its sides, or above and below. */
export function barsIn(place: Place, w: number, h: number): 'sides' | 'top' | null {
  if (place === 'project') return null
  const [pw, ph] = PLACE_SIZE[place]
  const d = w / h - pw / ph
  return Math.abs(d) < 0.01 ? null : d < 0 ? 'sides' : 'top'
}

/** Another format's file has that format's ending (one the user gave without any keeps it for the core to add). */
export const withExt = (path: string, f: Format): string => path.replace(/\.(mp4|mov|gif|wav|m4a)$/i, `.${EXT[f]}`)

/** The most bits a pixel takes in ProRes LT, 422 and HQ, up to 720p and above (measured with noise). */
const PRORES_BITS: Record<Quality, [number, number]> = { small: [1.95, 1.8], standard: [2.8, 2.55], high: [4.25, 3.8] }
const M4A_BITS: Record<Quality, number> = { small: 128_000, standard: 192_000, high: 320_000 }

/** The file's size, only where it can be said beforehand: sound has a set size a second, ProRes a most. The others
 *  depend on what is in the picture, and nothing is said. */
export function sizeOf(o: { format: Format; quality: Quality; alpha: boolean; width: number; height: number; fps: number; seconds: number }): { bytes: number; most: boolean } | null {
  const pcm = 48_000 * 2 * 24
  if (o.seconds <= 0) return null
  if (o.format === 'wav') return { bytes: (pcm / 8) * o.seconds, most: false }
  if (o.format === 'm4a') return { bytes: (M4A_BITS[o.quality] / 8) * o.seconds, most: false }
  if (o.format !== 'prores' || o.alpha) return null
  const bits = PRORES_BITS[o.quality][o.width * o.height <= 1280 * 720 ? 0 : 1]
  return { bytes: ((bits * o.width * o.height * o.fps + pcm) / 8) * o.seconds, most: true }
}

/** `850 KB`, `34 MB`, `1.2 GB`: two figures say as much as is known. */
export function roughBytes(n: number): string {
  const f = formats()
  const [v, said] = n >= 1e9 ? [n / 1e9, f.gb] : n >= 1e6 ? [n / 1e6, f.mb] : [n / 1e3, f.kb]
  return said(Math.max(1, Number(v.toPrecision(2))))
}
