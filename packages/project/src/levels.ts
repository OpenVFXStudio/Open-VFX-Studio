// What a sound layer comes out as at a frame: the preview plays it (apps/studio preview/gain.ts), the render writes the
// same numbers into its filters (ovs-render compose/sound.rs and graph.rs). conformance/sound/levels.json holds both to
// it: this module works its levels out, the Rust test renders the same projects and measures them.
import { rampGain } from './cuts.js'
import type { Layer } from './resolve.js'
import { ducksDb, mixMatrix, type DuckPoints, type Matrix } from './sound.js'
import { layerValuesAt } from './values.js'

/** What the render makes of a file's channels before anything else: ffmpeg spreads one channel over two at -3 dB each,
 *  where a browser plays it at full level on both sides. Files with two or more are the same in both. */
export const channelGain = (channels: number | undefined): number => (channels === 1 ? Math.SQRT1_2 : 1)

/** The layer's own level at timeline `frame` (may be fractional): its volume keys, then its fades and a transition's
 *  crossfade, for a file of `channels`. */
export function layerGain(layer: Pick<Layer, 'start' | 'keyFrom' | 'speed' | 'transform' | 'color' | 'volumeDb' | 'effects' | 'ramps'>, frame: number, channels?: number): number {
  return 10 ** (layerValuesAt(layer, frame).volumeDb / 20) * rampGain(layer.ramps, frame) * channelGain(channels)
}

/** Left and right of the file to left and right of the output, at timeline `frame`. `points`: what the ducked tracks do. */
export function layerLevels(layer: Layer, frame: number, channels?: number, points: (sequence: string, track: string) => DuckPoints | undefined = () => undefined): Matrix {
  const g = layerGain(layer, frame, channels) * 10 ** (ducksDb(layer.ducks, points, frame) / 20)
  return mixMatrix(layer.mix).map((v) => v * g) as Matrix
}
