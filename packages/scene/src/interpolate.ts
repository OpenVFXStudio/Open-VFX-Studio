import { Easing } from './easing'

export { Easing }

export interface InterpolateOptions {
  /** Clamp to the output range outside the input range. Default true. */
  clamp?: boolean
  easing?: (t: number) => number
}

/** Piecewise-linear mapping of `value` from `input` stops to `output` stops. */
export function interpolate(
  value: number,
  input: number[],
  output: number[],
  opts: InterpolateOptions = {},
): number {
  if (input.length !== output.length || input.length < 2) {
    throw new Error('interpolate: input and output must have the same length (>= 2)')
  }
  for (let i = 1; i < input.length; i++) {
    if (!(input[i]! > input[i - 1]!)) throw new Error('interpolate: input must be strictly increasing')
  }
  const clamp = opts.clamp ?? true
  const easing = opts.easing ?? Easing.linear
  const last = input.length - 1
  if (clamp) {
    if (value <= input[0]!) return output[0]!
    if (value >= input[last]!) return output[last]!
  }
  // choose the segment; outside the range extrapolate from the nearest end segment
  let i = 0
  while (i < last - 1 && value > input[i + 1]!) i++
  const x0 = input[i]!, x1 = input[i + 1]!, y0 = output[i]!, y1 = output[i + 1]!
  const t = (value - x0) / (x1 - x0)
  const eased = t >= 0 && t <= 1 ? easing(t) : t
  return y0 + (y1 - y0) * eased
}
