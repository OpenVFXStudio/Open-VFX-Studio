// The preview's mixing desk: every playing <audio>/<video> goes through Web Audio, as the render's graph mixes it.
//
//   element -> its own gain -> its strips (left and right into left and right) -> its track -> master -> preview volume
//
// The strips of a sound (its track, the masters, the tracks it is nested in: @ovs/project sound.ts) are worked out to
// one 2x2 mix per element, so the track and master nodes only add up; the meters read them there. The preview's own
// volume and mute come last: how loud the user listens moves no meter. An element is routed when it first plays (the
// browser wants a click before any sound, and an element can be routed only once). Without Web Audio an element plays
// what its `volume` can: no pan, nothing over the file's own level.
import { IDENTITY, type Matrix } from '@ovs/project/sound'
import { usePreviewPrefs } from './prefs'

/** What an element plays at: its own gain, its strips as one mix, and the track of the open sequence it is on. */
export type Strip = { gain: number; mix: Matrix; track: string }

type Route = { gain: GainNode; mix: GainNode[]; nodes: AudioNode[]; out: AudioNode; track: string }
type Meter = { left: AnalyserNode; right: AnalyserNode }
type Desk = { ctx: AudioContext; master: GainNode; monitor: GainNode; tracks: Map<string, GainNode>; meters: Map<string | null, Meter> }

const routes = new WeakMap<HTMLMediaElement, Route>()
let desk: Desk | null | undefined

/** Gains glide this fast (a time constant, in seconds) while a sound plays: they are set once a frame, and a step from
 *  one frame to the next is heard as a buzz. */
const GLIDE = 0.004

/** Two channels in and out, whatever comes: one channel becomes both sides, more than two are folded into them. */
function stereo<T extends AudioNode>(n: T): T {
  n.channelCount = 2
  n.channelCountMode = 'explicit'
  n.channelInterpretation = 'speakers'
  return n
}

const listening = (): number => {
  const { volume, muted, hushed } = usePreviewPrefs.getState()
  return muted || hushed ? 0 : volume
}

function theDesk(): Desk | null {
  if (desk !== undefined) return desk
  const Ctor = (globalThis as { AudioContext?: typeof AudioContext }).AudioContext
  if (!Ctor) return null
  try {
    // The render's rate: the meters read the samples it would write.
    const ctx = new Ctor({ sampleRate: 48000 })
    const [master, monitor] = [stereo(ctx.createGain()), ctx.createGain()]
    master.connect(monitor)
    monitor.connect(ctx.destination)
    monitor.gain.value = listening()
    usePreviewPrefs.subscribe(() => void (monitor.gain.value = listening()))
    return (desk = { ctx, master, monitor, tracks: new Map(), meters: new Map() })
  } catch {
    return (desk = null) // no sound device, or the browser refuses: elements play by themselves
  }
}

function trackOf(d: Desk, id: string): GainNode {
  let t = d.tracks.get(id)
  if (!t) {
    t = stereo(d.ctx.createGain())
    t.connect(d.master)
    d.tracks.set(id, t)
  }
  return t
}

function route(el: HTMLMediaElement, d: Desk, track: string): Route | null {
  try {
    const { ctx } = d
    const src = ctx.createMediaElementSource(el)
    const gain = stereo(ctx.createGain())
    const [split, merge] = [ctx.createChannelSplitter(2), ctx.createChannelMerger(2)]
    src.connect(gain)
    gain.connect(split)
    // left = mix[0]*L + mix[1]*R, right = mix[2]*L + mix[3]*R
    const mix = [0, 1, 2, 3].map((i) => {
      const g = ctx.createGain()
      split.connect(g, i % 2)
      g.connect(merge, 0, i < 2 ? 0 : 1)
      return g
    })
    merge.connect(trackOf(d, track))
    const r: Route = { gain, mix, nodes: [src, gain, split, ...mix, merge], out: merge, track }
    routes.set(el, r)
    return r
  } catch {
    return null // already routed elsewhere
  }
}

function set(p: AudioParam, v: number, ctx: AudioContext, glide: boolean): void {
  if (Math.abs(p.value - v) < 1e-7) return
  if (glide) p.setTargetAtTime(v, ctx.currentTime, GLIDE)
  else {
    p.cancelScheduledValues(0)
    p.value = v
  }
}

/** Plays `el` at its strip. `playing`: it plays now, or starts to; `was`: it did already (its level glides). */
export function playSound(el: HTMLMediaElement, s: Strip, playing: boolean, was = false): void {
  const g = Math.max(0, Number.isFinite(s.gain) ? s.gain : 0)
  const d = playing || routes.has(el) ? theDesk() : null
  const r = d && (routes.get(el) ?? route(el, d, s.track))
  if (!d || !r) {
    const [a, b, c, e] = s.mix
    // Both sides as one: what the strips leave of a sound of the same power left and right.
    el.volume = Math.min(1, g * Math.sqrt((a * a + b * b + c * c + e * e) / 2) * usePreviewPrefs.getState().volume)
    el.muted = listening() === 0
    return
  }
  el.volume = 1
  el.muted = false
  if (r.track !== s.track) {
    r.out.disconnect()
    r.out.connect(trackOf(d, s.track))
    r.track = s.track
  }
  set(r.gain.gain, g, d.ctx, was)
  r.mix.forEach((n, i) => set(n.gain, s.mix[i]!, d.ctx, was))
  if (playing) resumeAudio()
}

/** `el` makes no sound: it is not heard, or it waits. */
export function silence(el: HTMLMediaElement): void {
  el.muted = true
}

/** The element is gone: so are its nodes. */
export function dropSound(el: HTMLMediaElement): void {
  for (const n of routes.get(el)?.nodes ?? []) n.disconnect()
}

let resting = false
/** A routed element is silent while the audio context is suspended (it starts so until a click): wake it to play. */
export function resumeAudio(): void {
  // (Its state still says it runs for a moment after it was sent to rest.)
  if (!desk || !(resting || desk.ctx.state === 'suspended')) return
  resting = false
  void desk.ctx.resume().catch(() => undefined)
}
/** Nothing plays: the audio context rests until something does. While it runs, the browser keeps every element it has
 *  ever carried, also those that are gone from the page (over a hundred page nodes for each cut that was played). */
export function restAudio(): void {
  if (!desk || resting) return
  resting = true
  void desk.ctx.suspend().catch(() => undefined)
}

const samples = new Float32Array(2048)
function peakOf(a: AnalyserNode): number {
  a.getFloatTimeDomainData(samples)
  let max = 0
  for (const v of samples) if (v > max) max = v
    else if (-v > max) max = -v
  return max
}

/** The loudest sample (1 is full scale) of the last 43 ms on the left and the right of a track of the open sequence, or
 *  of the master (`null`); null when nothing has played there. */
export function peaks(track: string | null): [number, number] | null {
  const from = desk && (track === null ? desk.master : desk.tracks.get(track))
  if (!desk || !from) return null
  let m = desk.meters.get(track)
  if (!m) {
    const { ctx } = desk
    const split = ctx.createChannelSplitter(2)
    from.connect(split)
    const side = (i: number) => {
      const a = ctx.createAnalyser()
      a.fftSize = samples.length
      split.connect(a, i)
      return a
    }
    m = { left: side(0), right: side(1) }
    desk.meters.set(track, m)
  }
  return [peakOf(m.left), peakOf(m.right)]
}

export { IDENTITY }
