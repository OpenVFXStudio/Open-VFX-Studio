// The level meters' numbers (pure), and the one clock that moves every meter while the preview plays. A meter jumps to
// a peak at once and falls slowly, so the eye can read it; a line stays at the last peak for a moment; the light over it
// comes on when a sample went over full scale (it is cut off in the file) and stays until playback starts again or it
// is clicked.
import { peaks } from '../preview/soundGraph'
import { useStudio } from '../store'

/** The quietest level a meter shows, in dB below full scale. */
export const METER_FLOOR = -60
/** How fast a meter falls, in dB a second, and how long its peak line stays, in seconds. */
const FALL = 26
const HOLD = 1.4
/** A sample over full scale; what a round trip through floats adds is none. */
const OVER = 1.0005

/** Where a level stands on a meter, 0 to 1: the top 20 dB, where a mix lives, take more than half of it. */
export const meterPart = (db: number): number => (db <= METER_FLOOR ? 0 : db >= 0 ? 1 : ((db - METER_FLOOR) / -METER_FLOOR) ** 1.6)

export type Reading = { /** What the bar shows, dB. */ db: number; /** The peak line, dB. */ hold: number; /** Seconds the line still stays. */ left: number; /** A sample went over full scale. */ over: boolean }
export const RESTING: Reading = { db: -Infinity, hold: -Infinity, left: 0, over: false }

/** The meter `dt` seconds later, with `peak` (1 is full scale) as the loudest sample since. */
export function meterStep(was: Reading, peak: number, dt: number): Reading {
  const now = peak > 0 ? 20 * Math.log10(peak) : -Infinity
  const db = Math.max(now, was.db - FALL * dt)
  const left = was.left - dt
  const held = now >= was.hold ? { hold: now, left: HOLD } : left > 0 ? { hold: was.hold, left } : { hold: Math.max(db, was.hold - FALL * dt), left: 0 }
  return { db: db < METER_FLOOR ? -Infinity : db, hold: held.hold < METER_FLOOR ? -Infinity : held.hold, left: held.left, over: was.over || peak > OVER }
}

export type Meter = { /** The track; null: the master. */ track: string | null; /** What the peaks are taken times: the track's meter leaves the master out. */ times(): number; sides: [Reading, Reading]; show(sides: [Reading, Reading]): void }
const meters = new Set<Meter>()
let raf = 0
let last = 0

const still = (r: Reading) => r.db === -Infinity && r.hold === -Infinity
function tick(at: number): void {
  const dt = Math.min(0.1, Math.max(0, (at - last) / 1000))
  last = at
  const { playing } = useStudio.getState()
  let moving = playing
  for (const m of meters) {
    const p = playing ? peaks(m.track) : null
    const k = m.times()
    const was = m.sides
    m.sides = [meterStep(was[0], (p?.[0] ?? 0) * k, dt), meterStep(was[1], (p?.[1] ?? 0) * k, dt)]
    if (!was.every(still) || !m.sides.every(still)) m.show(m.sides)
    if (!m.sides.every(still)) moving = true
  }
  raf = moving && meters.size ? requestAnimationFrame(tick) : 0
}
function run(): void {
  if (raf || !meters.size) return
  last = performance.now()
  raf = requestAnimationFrame(tick)
}
/** The light over a meter goes out. */
export function unlight(m: Meter): void {
  m.sides = [{ ...m.sides[0], over: false }, { ...m.sides[1], over: false }]
  m.show(m.sides)
}

let heard: (() => void) | undefined
export function addMeter(m: Meter): () => void {
  meters.add(m)
  // A new start: the lights say what this playback did.
  heard ??= useStudio.subscribe((s, was) => {
    if (s.playing === was.playing) return
    if (s.playing) for (const x of meters) unlight(x)
    run()
  })
  if (useStudio.getState().playing) run()
  return () => {
    meters.delete(m)
    if (meters.size) return
    heard?.()
    heard = undefined
    cancelAnimationFrame(raf)
    raf = 0
  }
}
