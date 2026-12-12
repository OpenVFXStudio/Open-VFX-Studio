// The standard easing curves (in / out / inOut for each family), cubicBezier and steps, as plain functions of t in [0, 1].
type Ease = (t: number) => number

const pow = (n: number) => ({
  in: (t: number) => Math.pow(t, n),
  out: (t: number) => 1 - Math.pow(1 - t, n),
  inOut: (t: number) => (t < 0.5 ? Math.pow(2, n - 1) * Math.pow(t, n) : 1 - Math.pow(-2 * t + 2, n) / 2),
})
const quad = pow(2), cubic = pow(3), quart = pow(4), quint = pow(5)

const c1 = 1.70158
const c2 = c1 * 1.525
const c3 = c1 + 1
const c4 = (2 * Math.PI) / 3
const c5 = (2 * Math.PI) / 4.5

const outBounce: Ease = (t) => {
  const n1 = 7.5625, d1 = 2.75
  if (t < 1 / d1) return n1 * t * t
  if (t < 2 / d1) return n1 * (t -= 1.5 / d1) * t + 0.75
  if (t < 2.5 / d1) return n1 * (t -= 2.25 / d1) * t + 0.9375
  return n1 * (t -= 2.625 / d1) * t + 0.984375
}

export const Easing = {
  linear: (t: number): number => t,
  inSine: (t: number): number => 1 - Math.cos((t * Math.PI) / 2),
  outSine: (t: number): number => Math.sin((t * Math.PI) / 2),
  inOutSine: (t: number): number => -(Math.cos(Math.PI * t) - 1) / 2,
  inQuad: quad.in, outQuad: quad.out, inOutQuad: quad.inOut,
  inCubic: cubic.in, outCubic: cubic.out, inOutCubic: cubic.inOut,
  inQuart: quart.in, outQuart: quart.out, inOutQuart: quart.inOut,
  inQuint: quint.in, outQuint: quint.out, inOutQuint: quint.inOut,
  inExpo: (t: number): number => (t === 0 ? 0 : Math.pow(2, 10 * t - 10)),
  outExpo: (t: number): number => (t === 1 ? 1 : 1 - Math.pow(2, -10 * t)),
  inOutExpo: (t: number): number =>
    t === 0 ? 0 : t === 1 ? 1 : t < 0.5 ? Math.pow(2, 20 * t - 10) / 2 : (2 - Math.pow(2, -20 * t + 10)) / 2,
  inCirc: (t: number): number => 1 - Math.sqrt(1 - t * t),
  outCirc: (t: number): number => Math.sqrt(1 - (t - 1) * (t - 1)),
  inOutCirc: (t: number): number =>
    t < 0.5 ? (1 - Math.sqrt(1 - (2 * t) ** 2)) / 2 : (Math.sqrt(1 - (-2 * t + 2) ** 2) + 1) / 2,
  inBack: (t: number): number => c3 * t * t * t - c1 * t * t,
  outBack: (t: number): number => 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2),
  inOutBack: (t: number): number =>
    t < 0.5
      ? ((2 * t) ** 2 * ((c2 + 1) * 2 * t - c2)) / 2
      : ((2 * t - 2) ** 2 * ((c2 + 1) * (t * 2 - 2) + c2) + 2) / 2,
  inElastic: (t: number): number =>
    t === 0 ? 0 : t === 1 ? 1 : -Math.pow(2, 10 * t - 10) * Math.sin((t * 10 - 10.75) * c4),
  outElastic: (t: number): number =>
    t === 0 ? 0 : t === 1 ? 1 : Math.pow(2, -10 * t) * Math.sin((t * 10 - 0.75) * c4) + 1,
  inOutElastic: (t: number): number =>
    t === 0
      ? 0
      : t === 1
        ? 1
        : t < 0.5
          ? -(Math.pow(2, 20 * t - 10) * Math.sin((20 * t - 11.125) * c5)) / 2
          : (Math.pow(2, -20 * t + 10) * Math.sin((20 * t - 11.125) * c5)) / 2 + 1,
  inBounce: (t: number): number => 1 - outBounce(1 - t),
  outBounce,
  inOutBounce: (t: number): number => (t < 0.5 ? (1 - outBounce(1 - 2 * t)) / 2 : (1 + outBounce(2 * t - 1)) / 2),
}

/** The CSS cubic-bezier(x1, y1, x2, y2) timing function. */
export function cubicBezier(x1: number, y1: number, x2: number, y2: number): Ease {
  const cx = 3 * x1, bx = 3 * (x2 - x1) - cx, ax = 1 - cx - bx
  const cy = 3 * y1, by = 3 * (y2 - y1) - cy, ay = 1 - cy - by
  const sx = (u: number) => ((ax * u + bx) * u + cx) * u
  const sy = (u: number) => ((ay * u + by) * u + cy) * u
  const dx = (u: number) => (3 * ax * u + 2 * bx) * u + cx
  const solve = (x: number): number => {
    let u = x
    for (let i = 0; i < 8; i++) {
      const err = sx(u) - x
      if (Math.abs(err) < 1e-7) return u
      const d = dx(u)
      if (Math.abs(d) < 1e-6) break
      u -= err / d
    }
    let lo = 0, hi = 1
    u = x
    for (let i = 0; i < 60; i++) {
      const v = sx(u)
      if (Math.abs(v - x) < 1e-7) return u
      if (x > v) lo = u
      else hi = u
      u = (lo + hi) / 2
    }
    return u
  }
  return (t) => (t <= 0 ? 0 : t >= 1 ? 1 : sy(solve(t)))
}

/** The CSS steps(n, jump-end | jump-start) timing function. */
export function steps(n: number, position: 'start' | 'end' = 'end'): Ease {
  return (t) => {
    if (t >= 1) return 1
    if (t < 0) return 0
    if (t === 0) return position === 'start' ? 1 / n : 0
    return (position === 'start' ? Math.ceil(t * n) : Math.floor(t * n)) / n
  }
}
