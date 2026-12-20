// How loud a preview <audio>/<video> plays. A clip's volumeDb may be above 0 (set_volume, level_audio): the render
// applies the full gain (ffmpeg `volume=XdB`, amix without normalising), but an element's `volume` stops at 1. So a
// gain above 1 routes the element through a Web Audio gain node, and from then on that node carries the whole gain
// (an element can be routed only once). Gains of 1 or less stay on `volume`: no audio context until one is needed.
type Route = { gain: GainNode }

const routes = new WeakMap<HTMLMediaElement, Route>()
let ctx: AudioContext | null = null

function context(): AudioContext | null {
  if (ctx) return ctx
  const Ctor = (globalThis as { AudioContext?: typeof AudioContext }).AudioContext
  if (!Ctor) return null
  ctx = new Ctor()
  return ctx
}

function route(el: HTMLMediaElement): Route | null {
  const had = routes.get(el)
  if (had) return had
  const c = context()
  if (!c) return null
  try {
    const gain = c.createGain()
    c.createMediaElementSource(el).connect(gain)
    gain.connect(c.destination)
    const r = { gain }
    routes.set(el, r)
    return r
  } catch {
    return null // already routed elsewhere, or the browser refuses: play what `volume` can
  }
}

/** Plays `el` at a linear gain (1 = as recorded); above 1 is louder than the file, as in the render. */
export function setGain(el: HTMLMediaElement, gain: number): void {
  const g = Math.max(0, Number.isFinite(gain) ? gain : 0)
  const r = routes.get(el) ?? (g > 1 ? route(el) : null)
  if (r) {
    el.volume = 1
    r.gain.gain.value = g
    if (ctx?.state === 'suspended') void ctx.resume().catch(() => undefined)
  } else el.volume = Math.min(1, g)
}

/** A routed element is silent while the audio context is suspended (it starts so until a click): wake it to play. */
export function resumeAudio(): void {
  if (ctx?.state === 'suspended') void ctx.resume().catch(() => undefined)
}
