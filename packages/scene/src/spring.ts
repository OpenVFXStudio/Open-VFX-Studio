export interface SpringOptions {
  frame: number
  fps: number
  stiffness?: number
  damping?: number
  mass?: number
}

const SUBSTEPS = 8

/** Damped spring going from 0 to 1, integrated numerically in 1/fps steps (subdivided for stability). */
export function spring({ frame, fps, stiffness = 100, damping = 10, mass = 1 }: SpringOptions): number {
  if (!(frame > 0)) return 0
  const dt = 1 / fps / SUBSTEPS
  const whole = Math.floor(frame)
  let x = 0
  let v = 0
  let prev = 0
  const step = () => {
    for (let s = 0; s < SUBSTEPS; s++) {
      const a = (-stiffness * (x - 1) - damping * v) / mass
      v += a * dt
      x += v * dt
    }
  }
  for (let f = 0; f < whole; f++) {
    prev = x
    step()
  }
  const frac = frame - whole
  if (frac === 0) return x
  prev = x
  step()
  return prev + (x - prev) * frac
}
