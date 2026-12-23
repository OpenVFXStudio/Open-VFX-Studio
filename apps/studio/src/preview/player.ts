// Preview player model. `layersAt(frame)` is the pure part: which DOM layers are active at a frame, in z order,
// with project-relative media paths (the component maps them to /media URLs with the media token, R25).
// The preview may differ from the final render (spec): proxies, CSS compositing, no captions styling.
import type { CSSProperties } from 'react'
import { resolveTimeline, type Layer, type LayerMask } from '@ovs/project/resolve'
import { layerPagePropsAt, layerShapesAt, layerValuesAt, type FrameValues, type PageProps, type ShapeAt } from '@ovs/project/values'
import { pictureReach, pictureSpan, rampGain, sequenceEdges, soundReach, type Edges, type LayerCut } from '@ovs/project/cuts'
import { itemEnd, wordAt, type Blend, type CaptionLook, type Chroma, type ClipItem, type Color, type PageEffect, type Project, type Sequence, type Steady } from '@ovs/project'
import { CURVE_KEYS, WHEEL_KEYS } from '@ovs/project/grade'
import { isKeyed } from '@ovs/project/keys'
import { ducksDb, mixMatrix, toneOf, withoutNoise, type Matrix } from '@ovs/project/sound'
import { clipSpeedMap, isReverse, keyTime, rate, shownFrame, type SpeedMap } from '@ovs/project/timemap'
import type { Ducking } from '../sound/ducking'
import { firstOf } from '../smooth/made'
import { useBefore } from '../sound/before'
import { useStudio } from '../store'
import { captionShift } from '../words/stack'
import { withAdjustments } from './adjust'

export type Bounds = { x: number; y: number; w: number; h: number }
/** Which file of an asset a layer plays: the proxy when there is one, else the original (I2: served by asset id). */
/** version: the proxy's height and colours when it was made, so a proxy made again loads under a new URL. */
type AssetRef = { assetId: string; variant: 'original' | 'proxy'; version: string }
/** A layer's picture size in its own pixels (an asset's width × height, a scene's the project's), null when unknown. */
export type Picture = { w: number; h: number }
/** How a layer is flipped and blended: the transform's fields that are not numbers. */
export type Look = { flipX?: boolean; flipY?: boolean; blend?: Blend }
type Common = Look & {
  itemId: string
  z: number
  start: number
  end: number
  /** The layer's plain numbers at the frame asked for (keys and preset effects worked out). */
  values: FrameValues
  picture: Picture | null
  /** Normalized (0..1) on-screen box, null = whole frame. */
  bounds: Bounds | null
  /** One side of a transition (CutStage.tsx): its blend goes on the two sides together, not on the layer, and so do the
   *  moves of an adjustment clip above (`moved`: shares of the frame). */
  cut?: LayerCut & { blend?: Blend; moved?: { x: number; y: number; scale: number } }
  /** Its drawn masks at the frame asked for. */
  shapes?: ShapeAt[]
  /** A clip's chroma key. */
  chroma?: Chroma
}
/** A clip's mask (the preview plays a masked proxy made by the core) and the clip this one is a linked copy of. */
type Masked = { mask?: LayerMask; chroma?: Chroma; steady?: LayerSteady; linkedTo?: string; /** The clip's sound is not heard (\`audio: false\`, or another track's solo): its video plays muted. */ silent?: boolean }
/** A steadied clip: the stretch of its source (frames, `to` not included) the core makes steadied for the preview, and
 *  what that is made from besides its request. */
export type LayerSteady = Steady & { from: number; to: number; version: string }
/** The clip has a colour block that changes the picture or a flash that is on: the preview draws it through the grade
 *  shader (GradedMedia). */
type Graded = { graded?: boolean }

/** A colour block that changes the picture: a value keyed or other than 0. An all-zero block takes no WebGL context. */
function gradesColour(c: Color | undefined): boolean {
  if (!c) return false
  if (WHEEL_KEYS.some((k) => c[k] !== undefined && c[k] !== 0) || CURVE_KEYS.some((k) => c[k] !== undefined)) return true
  if (c.lut !== undefined && c.lutStrength !== 0) return true
  return [c.exposure, c.contrast, c.saturation, c.temperature, c.vibrance].some((v) => v !== undefined && v !== 0)
}
/**
 * A clip with speed (spec "Clip speed", stage 2, and plan 2026-12-17-clip-speed Task 12, in Open-VFX-Studio-dev). The
 * layer's `mediaSec` is the source frame its time map shows; reversed, it counts in the clip's reversed proxy (the
 * source's `[in, out)` backwards), so the proxy plays forward. `wav` (a ramp or reverse): its sound comes from the
 * clip's speed WAV (an audio layer with `speedSound`) and its video plays muted.
 */
export type LayerSpeed = {
  reverse: boolean
  ramp: boolean
  item: string
  asset: string
  /** The source range the clip shows (`out` exclusive): the reversed proxy's range. */
  in: number
  out: number
  wav: boolean
  /** The shown source frame in seconds of the source: what the preview seeks to while it has no reversed proxy. */
  sourceSec: number
  /** What the clip's media is made from besides its request (project fps, the asset's file): a new one is new media. */
  version: string
  /** Smooth slow motion: what to ask for its file, and once that is made and its sound is there without it, the file. It has a
   *  picture for every frame of the timeline, turned round already: the layer plays at rate 1. */
  smooth?: { request: string; version: string; file?: SmoothFile }
}
/** `at`: the second of the file to show, which is second `source` of the source; `rate`: seconds of source that pass in one of
 *  the file there (below 0: backwards). */
type SmoothFile = { path: string; at: number; source: number; rate: number }
/** What the mixer does to the layer's sound (stage 4; soundGraph.ts): the track of the open sequence it is on, and its
 *  strips as one mix (left out when they change nothing). */
type Mixed = { track: string; mix?: Matrix }
/** The rate a clip's media plays at: `|speed|` at the frame, 1 without speed (times the transport's rate).
 *  `playSec`: `mediaSec` before it is rounded to a shown frame (the map's key time), which playing media is kept to. */
type Rated = { rate: number; playSec: number; speed?: LayerSpeed; /** A video whose sound is a file the core made (its tone): it plays muted. */ made?: boolean; /** Past its footage in a transition: this frame stands still. */ held?: true }
/** Where an effect host reads a page-effect clip's picture (plan 2026-12-18-effect-pages "Preview sources", in
 *  Open-VFX-Studio-dev): a project file it loads as a crossOrigin <video> (the clip's reversed proxy, its masked proxy or
 *  the asset's proxy), or bitmaps the studio posts of its own element (an image, a video with no such file yet). */
export type EffectSource = { kind: 'video'; path: string } | { kind: 'bitmap' }
/**
 * A video or image layer's place in its clip and its page effects (stage 3). `clipFrame`: timeline frames from the
 * clip's first frame (the page's `ovs.frame`); `sourceFrame`: the clip's key time there, where its keys are read (a clip
 * with speed: through its map, so it may be fractional). A clip with page effects that are on carries them in order,
 * each one's settings at that key time (`pageProps`; the host fills in the header's defaults) and its `effectSource`.
 */
type Paged = { clipFrame: number; sourceFrame: number; pages?: PageEffect[]; pageProps?: PageProps[]; effectSource?: EffectSource }
/** A clip as the studio has it (its speed map, its tone), sent with the sound request: the core answers for exactly
 *  this clip. `speed` and `tone` are JSON, null in it for a clip without one. */
type SoundMap = { speed: string; from: number; cut: number; duration: number; in: number; out: number; tone: string }
type SpeedSound = { sequence: string; item: string; map: SoundMap; version: string; /** Without the clip's noise tools (sound/before.ts). */ before?: boolean }
export type PlayerLayer =
  | (Common & AssetRef & Masked & Graded & Rated & Mixed & Paged & { type: 'video'; path: string; mediaSec: number; volume: number; hasAudio: boolean })
  | (Common & AssetRef & Masked & Graded & Paged & { type: 'image'; path: string })
  /** `speedSound`: the clip's own sound, made by the core (sequence and item of the clip, its map and tone), plays
   *  instead of `path`, timed to the clip on the timeline (`mediaSec` = frames from the clip's start / fps, `rate` 1).
   *  `meanwhile`: the clip has a tone whose file is not made yet; the layer asks for it, and until then the clip is
   *  heard without it ('own': from this layer's file, 'video': from its <video>). */
  | (Common & AssetRef & Rated & Mixed & { type: 'audio'; path: string; mediaSec: number; volume: number; speedSound?: SpeedSound; meanwhile?: 'own' | 'video' })
  | (Common & { type: 'scene'; src: string; props: Record<string, unknown>; sceneFrame: number; /** Item length in frames (the scene's durationInFrames). */ duration: number })
  | (Common & { type: 'caption'; text: string; style: string; look?: CaptionLook; /** The words it is said in and which one is being said, for a look that shows it. */ spoken?: { words: readonly string[]; at: number } })
  /** A blur item: `bounds` is its rectangle (0..1 of the frame); what is beneath it is blurred or pixelated. */
  | (Common & { type: 'blur'; bounds: Bounds; effect: 'blur' | 'pixelate'; /** Project pixels. */ strength: number })
  /** An adjustment clip: `values` change everything beneath it (adjust.ts). */
  | (Common & { type: 'adjustment' })

/** `ducking`: what the ducked tracks do (sound/ducking.ts), for the volume of the layers. */
export type LayerSource = { project: Project | null; sequences: Map<string, Sequence>; currentSequence: string | null; ducking?: Ducking }

/** Seconds of timeline resolved around the playhead; the window is reused while the playhead stays inside it. */
const WINDOW_SEC = 10

/** A clip's volumeDb as a linear gain; above 1 for positive dB, as the render plays it (preview/soundGraph.ts plays it). */
export const dbToVolume = (db: number): number => Math.max(0, 10 ** (db / 20))
/** How far playing media may run from the playhead before it is re-seeked. The playhead moves in whole frames while
 *  media time runs smoothly, so they are a frame or two apart all the time; every re-seek of playing sound is an
 *  audible click, and re-seeking on one frame made the preview crackle. */
const PLAY_DRIFT_SEC = 0.15
/** A playing <audio>/<video> is only re-seeked when it has really drifted: by more than 0.15 s, or a frame if longer.
 *  `silent`: a muted video whose sound is its speed WAV (a ramp, a reversed clip), at `layerRate`. Its re-seek makes no
 *  click, so it is re-seeked past two frames of the timeline and one frame of its own (`1 / layerRate` timeline
 *  frames): while a ramp changes its rate every frame, Chromium reads its time out in steps, up to a frame of its own
 *  behind the picture it shows (seen in the app: seeks every few frames of a 0.25x–1x ramp on a two-frame rule).
 *  Smaller drift is nudged (`mediaStep`). */
export const needsResync = (current: number, target: number, fps: number, silent = false, layerRate = 1): boolean =>
  Math.abs(current - target) > (silent ? (2 + 1 / layerRate) / fps : Math.max(PLAY_DRIFT_SEC, 1 / fps))
/** A linked copy (Subject on top) is moved onto its original's time when they drift apart by more than half a frame. */
export const followLinked = (copy: number, original: number, fps: number): number | null => (Math.abs(copy - original) > 0.5 / fps ? original : null)

/** The playback rates a media element takes (Chromium refuses others): a clip's speed times the transport's rate is
 *  kept inside them. Above the top one the element does not play: its picture steps (`scrub`). */
export const MEDIA_RATE_MIN = 0.0625
export const MEDIA_RATE_MAX = 16
const mediaRate = (r: number): number => Math.min(MEDIA_RATE_MAX, Math.max(MEDIA_RATE_MIN, r))
/** A seek goes this far into its frame: Chromium keeps a seek in whole microseconds, cut down, and a frame's time
 *  rounded, so a seek to a frame's exact start (16 / 60 s) can land just before it and show the frame before. */
export const SEEK_INTO_FRAME = 1e-5

/**
 * Rate nudges: playing media that is off the playhead by more than `NUDGE_START` timeline frames (but not enough to
 * re-seek) plays a little faster or slower until it is within `NUDGE_STOP` of it, or past it: one rate change on and
 * one off, no click (Chromium keeps the pitch). The nudge is the lag over `NUDGE_CATCH_UP_SEC` (it would be caught up
 * in that much time at the transport's 1x), between 2 % and 10 %; it grows if the lag does while it runs.
 */
const NUDGE_START = 0.5
const NUDGE_STOP = 0.1
const NUDGE_CATCH_UP_SEC = 1
const NUDGE_MIN = 0.02
const NUDGE_MAX = 0.1

/**
 * The nudge (a factor on the media's rate, 1 for none) for media `lag` timeline seconds behind the clock (negative:
 * ahead), given the nudge it plays with now.
 */
function nudgeFor(lag: number, now: number, fps: number): number {
  const frames = lag * fps
  const size = Math.min(NUDGE_MAX, Math.max(NUDGE_MIN, Math.abs(lag) / NUDGE_CATCH_UP_SEC))
  if (now !== 1) {
    const dir = now > 1 ? 1 : -1
    // Under way and not yet caught up: kept (grown if it falls further behind).
    if (frames * dir > NUDGE_STOP) return 1 + dir * Math.max(Math.abs(now - 1), size)
  }
  // Caught up (or none under way): none within half a frame, else a fresh one (the other way if it overshot).
  if (Math.abs(frames) <= NUDGE_START) return 1
  return 1 + Math.sign(frames) * size
}

/** What a media element should be told on a frame (`mediaStep`): a time to seek to (null: leave it), its playback
 *  rate, and whether to start or stop it (null: it already does what it should). `nudge`: the factor on the media's
 *  rate it plays with to catch up (1 none), for the next call. `scrub`: the rate is above what the element can play,
 *  so its picture steps, paused and silent. */
export type MediaStep = { seekTo: number | null; playbackRate: number; run: 'play' | 'pause' | null; nudge: number; scrub: boolean }

/**
 * The preview's media clock, one rule for the clip's <video>/<audio> (Media) and the effect host's video: from the
 * element's time, whether it runs and the nudge it plays with, and what the layer wants. `at`: the second of the file to
 * show at the playhead; `play`: the same before it is rounded to a frame, which playing media is kept to; `past`: the
 * fraction of a frame the transport's clock is past the playhead (`framesPast`), so media is kept to where the clock
 * is; `rate`: the transport's rate (0 paused); `layerRate`: the clip's `|speed|` there; `wavBacked`: a muted video
 * whose sound is its speed WAV; `stepped`: it never plays, it is seeked to the frame under the playhead on every frame
 * (a reversed clip with no reversed proxy).
 *
 * Paused or stepped, it lands on the exact frame. Above Chromium's 16x (the clip's rate times the transport's) it
 * cannot play: it steps the same way, without sound, as a scrub does. Playing, drift is measured in timeline time
 * (media time / the clip's rate). Large drift is re-seeked: a muted video whose sound is its speed WAV past two frames
 * at any speed (no click); media playing its own sound past `PLAY_DRIFT_SEC` of its own time or of the timeline,
 * whichever is longer (each re-seek of sound clicks). Smaller drift is caught up with a rate nudge (`nudgeFor`), which
 * keeps media, slowed clips with their own sound included, within a frame of the playhead. Speed changes the tempo
 * (the rate), never the pitch.
 */
export function mediaStep(
  el: { currentTime: number; paused: boolean; nudge?: number },
  want: { at: number; play: number; past?: number; fps: number; rate: number; layerRate: number; wavBacked: boolean; stepped: boolean },
): MediaStep {
  const base = want.rate * want.layerRate
  const scrub = want.rate > 0 && !want.stepped && base > MEDIA_RATE_MAX
  if (want.rate <= 0 || want.stepped || scrub) {
    const off = Math.abs(el.currentTime - want.at) > 1e-3
    return { seekTo: off ? want.at + SEEK_INTO_FRAME : null, playbackRate: 1, run: el.paused ? null : 'pause', nudge: 1, scrub }
  }
  const run: MediaStep['run'] = el.paused ? 'play' : null
  const target = want.play + ((want.past ?? 0) * want.layerRate) / want.fps
  const k = want.wavBacked ? want.layerRate : Math.max(1, want.layerRate)
  const seek: MediaStep = { seekTo: target + SEEK_INTO_FRAME, playbackRate: mediaRate(base), run, nudge: 1, scrub: false }
  if (needsResync(el.currentTime / k, target / k, want.fps, want.wavBacked, want.layerRate)) return seek
  const lag = (target - el.currentTime) / want.layerRate
  const nudge = nudgeFor(lag, el.nudge ?? 1, want.fps)
  const playbackRate = mediaRate(base * nudge)
  // At the edge of what the element plays (16x) a nudge cannot act: past a frame it is re-seeked.
  if (playbackRate !== base * nudge && Math.abs(lag) * want.fps > 1) return seek
  return { seekTo: null, playbackRate, run, nudge, scrub: false }
}

/** The transport's clock as the preview's playback tick last moved it: the timeline position in frames, with the
 *  fraction the playhead (a whole frame) drops. */
export const transportClock = { pos: 0 }
/** How far (0..1 of a frame) the transport's clock is past `frame`, the playhead a layer was worked out at; 0 when the
 *  clock is not on that frame. */
export function framesPast(frame: number): number {
  const d = transportClock.pos - frame
  return d > 0 && d < 1 ? d : 0
}

/** How an element's time is source time: `base + sign * currentTime` (a masked proxy is shifted; a reversed proxy runs
 *  backwards from the range's last frame, a smooth one as slowly as its clip). */
export type Clock = { base: number; sign: number }

/** Playing video elements by item id with their clocks (Preview's Media fills it), so a linked copy, and its effect
 *  host's video, can follow its original's clock. */
export const videoClocks = new Map<string, { el: HTMLVideoElement; clock: Clock }>()

/** Where the picture shown of a clip is, in source seconds, while its effect host's own video shows it (EffectFrame
 *  fills it): that video runs apart from the clip's hidden element, one to two frames off while playing. */
export const shownClocks = new Map<string, () => number>()

/** Where the picture shown of a clip is now, in source seconds: its effect host's video when one shows it, else its
 *  own element; undefined when neither plays. A linked copy (Subject on top) keeps to this, so the cut-out lies on the
 *  picture the viewer sees (following the hidden element showed the person twice, 2026-12-21). */
export function shownTime(itemId: string): number | undefined {
  const host = shownClocks.get(itemId)
  if (host) return host()
  const v = videoClocks.get(itemId)
  return v ? v.clock.base + v.clock.sign * v.el.currentTime : undefined
}

/** Where a video layer's element is kept: `at` and `play` as `mediaStep` takes them, its `clock`, and `stepped`. */
export type MediaTiming = { at: number; play: number; clock: Clock; stepped: boolean }

/**
 * The second of its file a video layer's element shows, for the file it plays: `asset` (the asset or its proxy),
 * `masked` (the masked preview proxy, which starts at the mask's first second: shifted by it) or `reversed` (the
 * reversed proxy, which counts its own time, `mediaSec`, back from the range's last frame) or `smooth`. A reversed clip playing
 * the asset (no reversed proxy yet, or masked or steadied) is `stepped`: seeked to its source frame on every frame, never played.
 * One rule for the clip's own <video> (Preview's VideoLayer) and the effect host's video (`effectTiming`).
 */
export function mediaTiming(l: Extract<PlayerLayer, { type: 'video' }>, file: 'asset' | 'masked' | 'reversed' | 'steadied' | 'smooth', fps: number): MediaTiming {
  const reverse = l.speed?.reverse ? l.speed : null
  const smooth = file === 'smooth' ? l.speed?.smooth?.file : undefined
  if (smooth) return { at: smooth.at, play: smooth.at, clock: { base: smooth.source - smooth.rate * smooth.at, sign: smooth.rate }, stepped: false }
  if (file === 'reversed' && reverse) return { at: l.mediaSec, play: l.playSec, clock: { base: (reverse.out - 1) / fps, sign: -1 }, stepped: !!l.held }
  const shift = file === 'masked' && l.mask ? l.mask.fromSec : file === 'steadied' && l.steady ? l.steady.from / fps : 0
  return { at: (reverse ? reverse.sourceSec : l.mediaSec) - shift, play: l.playSec - shift, clock: { base: shift, sign: 1 }, stepped: !!reverse || !!l.held }
}

/**
 * The timing of an effect host's own video (a page-effect layer whose `effectSource` is a file), by the file it names
 * (`effectSourceOf`: a masked proxy, a reversed proxy or the asset's proxy); null when the host goes by bitmaps.
 */
export function effectTiming(l: PlayerLayer, fps: number): MediaTiming | null {
  if (l.type !== 'video' || l.effectSource?.kind !== 'video') return null
  return mediaTiming(l, l.speed?.smooth?.file ? 'smooth' : l.steady ? 'steadied' : l.mask ? 'masked' : l.speed?.reverse ? 'reversed' : 'asset', fps)
}

// The media the core has made (masked and reversed proxies, speed WAVs) as one version, so a layer's `effectSource`
// follows a file that became ready while the playhead rests (Preview's memo listens).
let made = 0
const madeListeners = new Set<() => void>()
/** The version of the made media: bumped whenever `maskedReady` or `speedReady` changes. */
export const madeMedia = (): number => made
/** Tells whoever listens that `maskedReady` or `speedReady` changed. */
export function madeMediaChanged(): void {
  made++
  for (const l of [...madeListeners]) l()
}
/** Listens for made media (`useSyncExternalStore`); returns the way to stop. */
export function onMadeMedia(listener: () => void): () => void {
  madeListeners.add(listener)
  return () => madeListeners.delete(listener)
}

/** Item id → the clip it is a linked copy of, per sequence object. */
const links = new WeakMap<Sequence, Map<string, string>>()
function linkedTo(seq: Sequence | undefined, itemId: string): string | undefined {
  if (!seq) return undefined
  let m = links.get(seq)
  if (!m) {
    m = new Map()
    for (const t of seq.tracks)
      for (const i of t.items) if (i.type === 'clip' && i.linkedTo) m.set(i.id, i.linkedTo)
    links.set(seq, m)
  }
  return m.get(itemId)
}

/** The audio layer of a video's own sound at `frame` (an audio layer's: itself). The resolver puts it after the clip's
 *  pictures (several with transitions, cuts.ts), and leaves it out when the clip's sound is off or its track, or one it
 *  is nested in, is silenced by a solo. A cut's sound may end before its picture does. */
function soundOf(all: Layer[], l: Layer, frame: number): Layer | undefined {
  if (l.kind === 'audio') return l
  for (let i = l.z + 1; all[i]?.itemId === l.itemId; i++) {
    const a = all[i]!
    if (a.kind === 'audio') return a.start <= frame && frame < a.end ? a : undefined
  }
  return undefined
}

/** What the mixer does to a layer's sound (`sound`: a video's audio layer, or the audio layer itself). */
function mixed(all: Layer[], l: Layer, sound: Layer | undefined, seq: Sequence | undefined): Mixed {
  const root = memo?.layers === all ? memo.roots[l.z] : undefined
  const mix = sound?.mix
  return { track: (root !== undefined && seq?.tracks[root]?.id) || '', ...(mix ? { mix: mixMatrix(mix) } : {}) }
}

/** What the clips of a sequence do at their ends, per sequence object. */
const edgesOf = new WeakMap<Sequence, Map<string, Edges>>()
function edges(seq: Sequence | undefined, itemId: string): Edges | undefined {
  if (!seq) return undefined
  let e = edgesOf.get(seq)
  if (!e) edgesOf.set(seq, (e = sequenceEdges(seq)))
  return e.get(itemId)
}

/** Clip id → the clip and the id of the sequence it is on, per sequence object. */
const clipsBySeq = new WeakMap<Sequence, Map<string, ClipItem>>()
/** A clip and its sequence: the current sequence first, then the others (a clip inside a nested sequence). */
function findClip(sequences: Map<string, Sequence>, current: string, itemId: string): { sequence: string; clip: ClipItem } | null {
  const ids = [current, ...[...sequences.keys()].filter((k) => k !== current)]
  for (const id of ids) {
    const seq = sequences.get(id)
    if (!seq) continue
    let m = clipsBySeq.get(seq)
    if (!m) {
      m = new Map()
      for (const t of seq.tracks) for (const i of t.items) if (i.type === 'clip') m.set(i.id, i)
      clipsBySeq.set(seq, m)
    }
    const clip = m.get(itemId)
    if (clip) return { sequence: id, clip }
  }
  return null
}

/** A clip's map and tone as its sound is made (with what transitions play past its edges), as JSON, per clip and what it
 *  does at its ends. */
const soundMaps = new WeakMap<ClipItem, { edges: Edges | undefined; project: Project; before: boolean; map: SoundMap }>()
function soundMap(project: Project, c: ClipItem, e: Edges | undefined, before = false): SoundMap {
  const was = soundMaps.get(c)
  if (was && was.edges === e && was.before === before && (!e || was.project === project)) return was.map
  const r = soundReach(project, c, e)
  const map: SoundMap = { tone: JSON.stringify((before ? withoutNoise(toneOf(c.sound)) : toneOf(c.sound)) ?? null), speed: JSON.stringify(c.speed ?? null), from: r.map?.from ?? 0, cut: r.map?.cut ?? 0, duration: r.length, in: r.from, out: r.to }
  soundMaps.set(c, { edges: e, project, before, map })
  return map
}

/**
 * What the preview asks the core for a layer with speed: a reversed clip's reversed proxy, a speed WAV layer's sound
 * (`/api/speed/*`, Task 11). Null for anything else.
 */
export function speedRequest(l: PlayerLayer): string | null {
  if (l.type === 'audio' && l.speedSound) {
    return soundRequest(l.speedSound)
  }
  if (l.type === 'video' && l.speed?.reverse) return `/api/speed/reversed?asset=${encodeURIComponent(l.speed.asset)}&in=${l.speed.in}&out=${l.speed.out}`
  return null
}

const smoothRequest = (asset: string, m: SpeedMap, shown: { from: number; to: number }): string =>
  `/api/speed/smooth?asset=${encodeURIComponent(asset)}&speed=${encodeURIComponent(JSON.stringify(m.speed))}&from=${m.from}&cut=${m.cut}&start=${shown.from}&end=${shown.to}`

/** The sound the core makes for a clip with a tone, as the Sound tab asks for it; null without one. */
export function clipSoundRequest(project: Project, sequence: Sequence, clip: ClipItem): { request: string; version: string } | null {
  if (!toneOf(clip.sound)) return null
  const version = soundVersion(project, clip.asset, toneOf(clip.sound)?.clean)
  return { request: soundRequest({ sequence: sequence.id, item: clip.id, map: soundMap(project, clip, edges(sequence, clip.id)), version }), version }
}
/** What a clip's made sound is made from besides its request. */
const soundVersion = (project: Project, asset: string, clean?: number): string =>
  JSON.stringify([project.fps, project.assets[asset]?.path ?? '', project.assets[asset]?.durationFrames ?? 0, ...(clean ? [useBefore.getState().cleanings] : [])])

const soundRequest = ({ sequence, item, map: m, before }: SpeedSound): string =>
  `/api/speed/sound?sequence=${encodeURIComponent(sequence)}&item=${encodeURIComponent(item)}&speed=${encodeURIComponent(m.speed)}${m.speed === 'null' ? '' : `&from=${m.from}&cut=${m.cut}`}&duration=${m.duration}&in=${m.in}&out=${m.out}&tone=${encodeURIComponent(m.tone)}${before ? '&without=noise' : ''}`

/** What the preview asks the core for a masked layer's masked preview proxy (`/api/vfx/preview?…`); '' for none. */
export function maskRequest(l: PlayerLayer): string {
  if (l.type !== 'video' && l.type !== 'image') return ''
  const mask = l.mask
  if (!mask) return ''
  return `asset=${encodeURIComponent(l.assetId)}&mask=${encodeURIComponent(mask.assetId)}&invert=${mask.invert ? 1 : 0}&feather=${mask.feather}&grow=${mask.grow}`
}

/** What the preview asks the core for a steadied clip's file (masked as the clip is); null for any other layer. */
export function steadyRequest(l: PlayerLayer): string | null {
  if (l.type !== 'video' || !l.steady) return null
  const { from, to, amount, zoom } = l.steady
  const mask = maskRequest(l)
  return `/api/track/steadied?asset=${encodeURIComponent(l.assetId)}&from=${from}&to=${to}&amount=${amount}&zoom=${zoom}${mask ? mask.slice(mask.indexOf('&mask=')) : ''}`
}
/** Seconds of source a steadied file starts and ends on: a small trim plays the file already made. */
const STEADY_GRID_SEC = 5

/** Masked preview proxies the core has made, by `maskRequest`: their project paths. The preview fills it. */
export const maskedReady = new Map<string, string>()
/** Speed media the core has made (reversed proxies, speed WAVs), by `speedKey`: their project paths. */
export const speedReady = new Map<string, string>()
/** The key of a speed request in `speedReady`: the request and what its media is made from besides it. */
export const speedKey = (request: string, version = ''): string => `${request}\n${version}`

/** Where a page-effect layer's host reads its picture: the clip's reversed proxy once made (a reversed clip), its
 *  masked proxy once made (a masked clip), else the asset's proxy; bitmaps meanwhile, without one, and for images. A
 *  reversed masked clip goes by bitmaps: its masked proxy runs forward (the core makes it from the source as it is),
 *  so the studio's own element, seeked frame by frame, has the picture. */
function effectSourceOf(l: Extract<PlayerLayer, { type: 'video' | 'image' }>, proxy: string | null): EffectSource {
  // A keyed clip: its picture is cut out here, on its way to the host.
  if (l.type === 'image' || l.chroma) return { kind: 'bitmap' }
  let path: string | null | undefined
  if (l.speed?.smooth?.file) path = l.speed.smooth.file.path
  else if (l.steady) path = l.speed?.reverse ? null : speedReady.get(speedKey(steadyRequest(l)!, l.steady.version))
  else if (l.mask) path = l.speed?.reverse ? null : maskedReady.get(maskRequest(l))
  else if (l.speed?.reverse) path = speedReady.get(speedKey(speedRequest(l)!, l.speed.version))
  else path = proxy
  return path ? { kind: 'video', path } : { kind: 'bitmap' }
}

let memo: { project: Project; sequences: Map<string, Sequence>; seq: string; lo: number; hi: number; layers: Layer[]; /** The track of `seq` each layer is on (its index). */ roots: number[] } | null = null

/** `ahead`: resolved at least so many frames past `frame`, half a window at most. */
function windowLayers(project: Project, sequences: Map<string, Sequence>, seq: string, frame: number, ahead = 0): Layer[] {
  if (memo && memo.project === project && memo.sequences === sequences && memo.seq === seq && frame >= memo.lo && frame + ahead < memo.hi) return memo.layers
  const half = Math.round((WINDOW_SEC * project.fps) / 2)
  const lo = Math.max(0, frame - half)
  const hi = frame + half
  const roots: number[] = []
  const layers = resolveTimeline(project, sequences, seq, { start: lo, end: hi }, '', roots)
  memo = { project, sequences, seq, lo, hi, layers, roots }
  return layers
}

/** CSS mix-blend-mode for each blend: the modes that are exact with transparency in ffmpeg's `blend` and in CSS. */
const BLEND_CSS: Record<Blend, CSSProperties['mixBlendMode'] | undefined> = { normal: undefined, add: 'plus-lighter', screen: 'screen', multiply: 'multiply' }

const pct = (n: number) => `${Math.round(n * 1e6) / 1e6}%`

/**
 * The share (0..1) of a picture side `n` pixels long that a crop of `f` covers in the render: its box is slid in from
 * the edge to `n*f - n` (far side: `n - n*f`) and drawbox truncates that toward zero, so a part pixel is covered whole
 * (6.4 px covers 7 columns, 0.32 px covers 1). Same doubles as ffmpeg's expression, `f` at six places as the render
 * writes it.
 */
function cropShare(f: number, n: number, far: boolean): number {
  if (f <= 0) return 0
  const k = Math.round(f * 1e6) / 1e6
  const covered = far ? n - Math.trunc(n - n * k) : n + Math.trunc(n * k - n)
  return Math.min(n, Math.max(0, covered)) / n
}

/**
 * Where a layer sits on the W×H frame, from its values at a frame (as the render's full chain places it, ovs-render
 * compose/chain.rs `place`). The box is the picture fitted into the frame (contain; an unknown size takes the whole
 * frame and its media fits inside), centred at 50 % + x/W, 50 % + y/H, turned and then scaled in frame axes
 * (`scale(sx, sy) rotate(θ)`) about the anchor (project pixels from the picture's centre: moving it alone moves
 * nothing), with its opacity and blend. The crop is a `clip-path` inset on the box, outside the flipped `inner`
 * element: the render flips first and crops the picture as shown. Crops are % of the picture, rounded up to whole
 * source pixels as the render's boxes cover them when the size is known. The render puts a moving layer on whole
 * pixels; the preview may sit between them.
 */
export function placeStyle(v: FrameValues, t: Look, picture: Picture | null, W: number, H: number): { box: CSSProperties; inner: CSSProperties } {
  const known = picture && picture.w > 0 && picture.h > 0 ? picture : null
  const fit = known ? Math.min(W / known.w, H / known.h) : 0
  const bw = known ? known.w * fit : W
  const bh = known ? known.h * fit : H
  const box: CSSProperties = {
    position: 'absolute',
    left: pct(50 + (v.x / W) * 100),
    top: pct(50 + (v.y / H) * 100),
    width: pct((bw / W) * 100),
    height: pct((bh / H) * 100),
    transform: `translate(-50%, -50%) scale(${v.scale * v.scaleX}, ${v.scale * v.scaleY}) rotate(${v.rotation}deg)`,
    opacity: v.opacity,
  }
  if (v.anchorX !== 0 || v.anchorY !== 0) box.transformOrigin = `${pct(50 + (v.anchorX / bw) * 100)} ${pct(50 + (v.anchorY / bh) * 100)}`
  const [l, r, tp, b] = [v.cropLeft, v.cropRight, v.cropTop, v.cropBottom].map((f) => Math.min(1, Math.max(0, f))) as [number, number, number, number]
  if (l > 0 || r > 0 || tp > 0 || b > 0) {
    const [cl, cr, ct, cb] = known ? [cropShare(l, known.w, false), cropShare(r, known.w, true), cropShare(tp, known.h, false), cropShare(b, known.h, true)] : [l, r, tp, b]
    box.clipPath = `inset(${pct(ct * 100)} ${pct(cr * 100)} ${pct(cb * 100)} ${pct(cl * 100)})`
  }
  const blend = BLEND_CSS[t.blend ?? 'normal']
  if (blend) box.mixBlendMode = blend
  const inner: CSSProperties = { width: '100%', height: '100%' }
  if (t.flipX || t.flipY) inner.transform = `scale(${t.flipX ? -1 : 1}, ${t.flipY ? -1 : 1})`
  return { box, inner }
}

/**
 * The picture as shown, in the source pixels the render crops: the asset's size, the other way round when the loaded
 * media is (a phone video keeps its coded size on the asset, ffprobe's width/height with only a `rotated` flag, while
 * the browser and the render show it autorotated; a proxy is smaller but turned the same), and wider or higher when its
 * pixels are not square (HDV: stored 1440x1080, shown 1920x1080), which the media's shape tells. No media size yet, or a
 * square on either side: the asset's. No asset size: the media's own.
 */
export function shownPicture(asset: Picture | null, media: Picture | null): Picture | null {
  const loaded = media && media.w > 0 && media.h > 0 ? media : null
  if (!asset) return loaded
  if (!loaded || asset.w === asset.h || loaded.w === loaded.h) return asset
  const { w, h } = asset.w > asset.h !== loaded.w > loaded.h ? { w: asset.h, h: asset.w } : asset
  const wider = loaded.w / loaded.h / (w / h)
  // A small preview copy's sides are rounded.
  if (Math.abs(wider - 1) < 0.02) return { w, h }
  const even = (v: number) => Math.floor(v / 2 + 0.5) * 2
  return wider > 1 ? { w: even(w * wider), h } : { w, h: even(h / wider) }
}

/** The picture's on-screen box (0..1 of the frame), not turned: its centre where the render puts it (anchor included)
 *  and its fitted size times the width/height scale. Tells which layers a point or a region is over. */
function boundsOf(v: FrameValues, aw: number, ah: number, W: number, H: number): Bounds {
  const sx = v.scale * v.scaleX
  const sy = v.scale * v.scaleY
  const fit = Math.min(W / aw, H / ah)
  const bw = aw * fit * sx
  const bh = ah * fit * sy
  const a = (v.rotation * Math.PI) / 180
  const rx = v.anchorX * Math.cos(a) - v.anchorY * Math.sin(a)
  const ry = v.anchorX * Math.sin(a) + v.anchorY * Math.cos(a)
  const cx = W / 2 + v.x + v.anchorX - sx * rx
  const cy = H / 2 + v.y + v.anchorY - sy * ry
  return { x: (cx - bw / 2) / W, y: (cy - bh / 2) / H, w: bw / W, h: bh / H }
}

/** What every placed layer carries at `frame`: its values there, and its flip and blend. */
function placed(l: Layer, frame: number): Pick<Common, 'itemId' | 'z' | 'start' | 'end' | 'values' | 'cut' | 'shapes'> & Look {
  const t = l.transform
  const blend = t.blend && t.blend !== 'normal' ? { blend: t.blend } : {}
  return {
    itemId: l.itemId,
    z: l.z,
    start: l.start,
    end: l.end,
    values: layerValuesAt(l, frame),
    ...(l.shapes ? { shapes: layerShapesAt(l, frame) } : {}),
    ...(t.flipX ? { flipX: true } : {}),
    ...(t.flipY ? { flipY: true } : {}),
    ...(l.cut ? { cut: { ...l.cut, ...blend } } : blend),
  }
}

/** How many scenes off screen are kept loaded around the playhead. */
const STANDBY_SCENES = 4

/**
 * Scenes near the playhead (in the resolved window) that are not on screen, nearest first, each at the frame it
 * will show first: its first frame when it is ahead, its last when it is behind. The preview keeps their pages
 * loaded and hidden, so a scene shows at once when the playhead reaches it (building a scene page takes a moment).
 */
export function sceneStandby(frame: number, src: LayerSource = useStudio.getState()): Extract<PlayerLayer, { type: 'scene' }>[] {
  const { project, sequences, currentSequence } = src
  if (!project || !currentSequence || !sequences.has(currentSequence)) return []
  const { fps, width: W, height: H } = project
  let all: Layer[]
  try {
    all = windowLayers(project, sequences, currentSequence, frame)
  } catch {
    return []
  }
  const out: (Extract<PlayerLayer, { type: 'scene' }> & { gap: number })[] = []
  const shown = onScreen(all, frame)
  for (const l of all) {
    const s = l.source
    if (!('scene' in s) || (l.start <= frame && frame < l.end) || shown.has(l.itemId)) continue
    const at = frame < l.start ? l.start : l.end - 1
    const base = placed(l, at)
    out.push({
      ...base, type: 'scene', picture: { w: W, h: H }, bounds: boundsOf(base.values, W, H, W, H),
      src: s.scene, props: s.props, sceneFrame: sceneFrameAt(l, s.inSec, at, fps), duration: s.durationFrames ?? Math.round(s.inSec * fps) + (l.end - l.start),
      gap: Math.abs(at - frame),
    })
  }
  return out
    .sort((a, b) => a.gap - b.gap)
    .filter((l, i, by) => by.findIndex((o) => o.itemId === l.itemId && o.gap <= l.gap) === i)
    .slice(0, STANDBY_SCENES)
    .map(({ gap: _gap, ...l }) => l)
}

/** The items on screen at `frame`. */
const onScreen = (all: Layer[], frame: number): Set<string> => new Set(all.filter((l) => l.kind === 'video' && l.start <= frame && frame < l.end).map((l) => l.itemId))

/** A scene's own frame at `frame`: past its beginning or its end (a transition) its first or last one. */
function sceneFrameAt(l: Layer, inSec: number, frame: number, fps: number): number {
  const f = Math.round(inSec * fps) + (frame - l.start)
  return l.hold ? Math.min(l.hold.to - 1, Math.max(l.hold.from, f)) : f
}

/** Whether a clip's picture stands still at `frame`, past its footage. */
function heldAt(l: Layer, frame: number, fps: number): boolean {
  if (!l.hold || !('file' in l.source)) return false
  const t = frame - l.start
  const f = l.speed ? shownFrame(isReverse(l.speed.speed), keyTime(l.speed, t)) : Math.round(l.source.inSec * fps) + t
  return f < l.hold.from || f >= l.hold.to
}

/** The source range a clip shows, with what transitions show past its edges. */
function reachOf(project: Project, c: ClipItem, e: Edges | undefined): { in: number; out: number } {
  const r = pictureReach(project, c, e)
  return { in: r.from, out: r.to }
}

type FileSource = Extract<Layer['source'], { file: string }>

/**
 * The player layer of an asset's resolved layer at `frame`, or null: an audio layer whose <video> carries its sound
 * (`videoItems`), a masked clip outside its mask's range. `src` has a project and a current sequence; `all` are the
 * resolved layers `l` is one of.
 */
function assetLayer(l: Layer, s: FileSource, frame: number, src: LayerSource, all: Layer[], videoItems: ReadonlySet<string>): PlayerLayer | null {
  const project = src.project!
  const { sequences } = src
  const currentSequence = src.currentSequence!
  const { fps, width: W, height: H } = project
  const base = placed(l, frame)
  const path = s.proxy ?? s.file
  const meta = s.proxy ? project.assets[s.assetId]?.meta : undefined
  const at = meta?.proxyHeight == null || meta.proxyFps == null ? meta?.proxyHeight : `${meta.proxyHeight}@${meta.proxyFps}`
  const made = [at, meta?.proxyColour].filter((v) => v != null).join('-')
  const ref: AssetRef = { assetId: s.assetId, variant: s.proxy ? 'proxy' : 'original', version: made }
  // A clip with speed shows the source frame its time map gives (`sourceSec`), at |speed| there.
  const map = l.speed
  const sound = soundOf(all, l, frame)
  const before = !!sound?.tone && useBefore.getState().item === l.itemId
  const tone = before ? withoutNoise(sound.tone) : sound?.tone
  const found = map || tone || l.kind !== 'audio' ? findClip(sequences, currentSequence, l.itemId) : null
  let sourceSec = s.inSec + (frame - l.start) / fps
  let mediaSec = sourceSec
  const rated: Rated = { rate: 1, playSec: mediaSec }
  const version = soundVersion(project, s.assetId, tone?.clean)
  const seq = found ? sequences.get(found.sequence) : undefined
  // Smooth slow motion. A masked or steadied clip's files are made of its source as it is: here it plays those, the export is
  // smooth all the same.
  const own = map && found?.clip.smooth && !l.mask && !l.steady ? clipSpeedMap(found.clip) : null
  const smooth = own && found ? { request: smoothRequest(s.assetId, own, pictureSpan(found.clip, edges(seq, l.itemId))), version } : undefined
  const smoothPath = smooth && speedReady.get(speedKey(smooth.request, smooth.version))
  const smoothFrom = smoothPath ? firstOf(smoothPath) : null
  // Past its footage (a transition) the nearest frame stands still.
  const hold = l.hold
  const within = (f: number): number => (hold ? Math.min(hold.to - 1, Math.max(hold.from, f)) : f)
  if (hold && !map) {
    const asked = Math.round(sourceSec * fps)
    if (within(asked) !== asked) {
      sourceSec = mediaSec = rated.playSec = within(asked) / fps
      rated.held = true
    }
  }
  if (map && found) {
    const t = frame - l.start
    const reverse = isReverse(map.speed)
    const asked = shownFrame(reverse, keyTime(map, t))
    const shown = within(asked)
    if (shown !== asked) rated.held = true
    const kt = shown !== asked ? shown : keyTime(map, t)
    const clip = reverse ? reachOf(project, found.clip, edges(seq, l.itemId)) : found.clip
    const ramp = isKeyed(map.speed)
    sourceSec = shown / fps
    mediaSec = reverse ? (clip.out - 1 - shown) / fps : sourceSec
    rated.playSec = reverse ? (clip.out - 1 - kt) / fps : kt / fps
    rated.rate = rate(map.speed, map.cut + t)
    rated.speed = { reverse, ramp, item: l.itemId, asset: s.assetId, in: clip.in, out: clip.out, wav: ramp || reverse, sourceSec, version: reverse ? `${version}${made}` : version, ...(smooth ? { smooth } : {}) }
  }
  // A keyed volume follows the playhead (the render ramps it every 10 ms; the preview sets it per frame).
  // A fade of one frame is heard at its middle: at its start that frame would be silent.
  const into = sound?.ramps?.some((r) => r.end - r.start < 2) ? 0.5 : 0
  const volume = dbToVolume(base.values.volumeDb + ducksDb(sound?.ducks, (q, t) => src.ducking?.[q]?.[t], frame)) * rampGain(sound?.ramps, frame + into)
  const strip = mixed(all, l, sound, sequences.get(currentSequence))
  // The sound the core makes for the clip: a speed clip's through its map (a smooth file has none), a clip's with its tone.
  const speedSound = found && (tone || rated.speed?.wav || (smoothFrom !== null && s.hasAudio)) ? { sequence: found.sequence, item: l.itemId, map: soundMap(project, found.clip, edges(seq, l.itemId), before), version, ...(before ? { before } : {}) } : undefined
  const toned = !!speedSound && speedReady.has(speedKey(soundRequest(speedSound), version))
  if (l.kind === 'audio') {
    if (found && speedSound && (toned || rated.speed?.wav)) {
      // Made to the clip's length, with what transitions play past it: it plays at the timeline's pace.
      const { cut, in: from } = speedSound.map
      const intoClip = (map ? map.cut - cut : Math.round(s.inSec * fps) - from) + (frame - l.start)
      return { ...base, ...ref, ...strip, type: 'audio', picture: null, bounds: null, path, mediaSec: intoClip / fps, playSec: intoClip / fps, volume, rate: 1, speedSound }
    }
    const byVideo = videoItems.has(l.itemId) // the <video> element carries its own audio
    if (speedSound) return { ...base, ...ref, ...rated, ...strip, type: 'audio', picture: null, bounds: null, path, mediaSec, volume, speedSound, meanwhile: byVideo ? 'video' : 'own' }
    if (byVideo) return null
    return { ...base, ...ref, ...rated, ...strip, type: 'audio', picture: null, bounds: null, path, mediaSec, volume }
  }
  const asset = project.assets[s.assetId]
  const picture = asset?.width && asset.height ? { w: asset.width, h: asset.height } : null
  const bounds = boundsOf(base.values, picture?.w ?? W, picture?.h ?? H, W, H)
  // Outside its mask's range a masked clip keeps nothing (as in the render).
  if (l.mask && s.assetKind !== 'image' && (sourceSec < l.mask.fromSec || sourceSec >= l.mask.toSec)) return null
  const extra: Masked = { ...(l.mask ? { mask: l.mask } : {}) }
  const original = linkedTo(sequences.get(currentSequence), l.itemId)
  if (original) extra.linkedTo = original
  if (l.chroma) extra.chroma = l.chroma
  if (l.steady && found && asset) {
    const { in: a, out: b } = reachOf(project, found.clip, edges(seq, l.itemId))
    const grid = Math.max(1, Math.round(STEADY_GRID_SEC * fps))
    extra.steady = { ...l.steady, from: Math.floor(a / grid) * grid, to: Math.min(asset.durationFrames, Math.ceil(b / grid) * grid), version }
  }
  if ((tone || smoothFrom !== null) && toned) rated.made = true
  if (s.hasAudio && (!sound || rated.held)) extra.silent = true
  // Until its sound is there the clip plays as it is.
  if (map && smooth && smoothFrom !== null && rated.speed && (!s.hasAudio || extra.silent || toned || rated.speed.wav)) {
    const at = map.cut + (frame - l.start)
    rated.speed.smooth = { ...smooth, file: { path: smoothPath!, at: (at - smoothFrom) / fps, source: keyTime(map, frame - l.start) / fps, rate: rated.rate * (rated.speed.reverse ? -1 : 1) } }
    rated.rate = 1
    delete rated.held
  }
  const graded: Graded = gradesColour(l.color) || (l.effects ?? []).some((e) => e.effect === 'flash') ? { graded: true } : {}
  // Where the layer is in its clip: the frames it starts after the clip's first (`cut`; the resolved window may start
  // inside the clip), and the key time there (as `layerValuesAt` reads keys).
  const t = frame - l.start
  const cut = map ? map.cut - (found?.clip.speedCut ?? 0) : found ? Math.round(s.inSec * fps) - found.clip.in : 0
  const paged: Paged = { clipFrame: cut + t, sourceFrame: map ? keyTime(map, t) : (found?.clip.in ?? 0) + cut + t }
  if (l.pages) Object.assign(paged, { pages: l.pages, pageProps: layerPagePropsAt(l, frame) })
  const layer: Extract<PlayerLayer, { type: 'video' | 'image' }> =
    s.assetKind === 'image'
      ? { ...base, ...extra, ...graded, ...paged, assetId: s.assetId, variant: 'original', version: '', type: 'image', picture, bounds, path: s.file }
      : { ...base, ...ref, ...extra, ...graded, ...rated, ...strip, ...paged, type: 'video', picture, bounds, path, mediaSec, volume, hasAudio: s.hasAudio }
  if (l.pages) layer.effectSource = effectSourceOf(layer, s.proxy)
  return layer
}

/** At most this many effect hosts are mounted in the preview (each holds a WebGL2 context): the clips under the
 *  playhead first, then the nearest ahead (`effectStandby`). */
export const MAX_EFFECT_HOSTS = 6

/**
 * Clips with page effects near the playhead in the resolved window that are not on screen, nearest first, each at the
 * frame it will show first: its first frame when it is ahead, its last when it is behind (as `sceneStandby`); at most
 * `MAX_EFFECT_HOSTS`. The preview mounts their hosts hidden, as scenes keep standby pages, so an effect shows at once
 * when the playhead reaches it (loading a host and its pages takes a moment).
 */
export function effectStandby(frame: number, src: LayerSource = useStudio.getState()): PlayerLayer[] {
  const { project, sequences, currentSequence } = src
  if (!project || !currentSequence || !sequences.has(currentSequence)) return []
  let all: Layer[]
  try {
    all = windowLayers(project, sequences, currentSequence, frame)
  } catch {
    return []
  }
  const out: { l: PlayerLayer; gap: number }[] = []
  // One on screen with its pages has its host; one without them yet gets a transition's page made ready.
  const shown = new Set(all.filter((l) => l.start <= frame && frame < l.end && l.pages).map((l) => l.itemId))
  for (const l of all) {
    const s = l.source
    if (!('file' in s) || l.kind !== 'video' || !l.pages || (l.start <= frame && frame < l.end) || shown.has(l.itemId)) continue
    const at = frame < l.start ? l.start : l.end - 1
    const a = assetLayer(l, s, at, src, all, new Set())
    if (a) out.push({ l: a, gap: Math.abs(at - frame) })
  }
  return out
    .sort((a, b) => a.gap - b.gap)
    .filter((o, i, by) => by.findIndex((p) => p.l.itemId === o.l.itemId && p.gap <= o.gap) === i)
    .slice(0, MAX_EFFECT_HOSTS)
    .map((o) => o.l)
}

/**
 * A crop on an effect layer (crops are % of the clip's picture) as % of the W×H frame the page draws: the picture
 * fits inside the frame (contain), so each side `c > 0` becomes `((F − p)/2 + c·p)/F` with `p` the fitted picture's
 * side and `F` the frame's (the margin beyond it is cut too); 0 stays 0. Order left, right, top, bottom; sides clamp to
 * 0..1. An unknown picture size leaves them as they are. The Rust `effect_crop` (ovs-render compose/chain.rs).
 */
export function effectCrop(crops: [number, number, number, number], picture: Picture, W: number, H: number): [number, number, number, number] {
  const { w: pw, h: ph } = picture
  if (!(pw > 0 && ph > 0 && W > 0 && H > 0)) return crops
  const k = Math.min(W / pw, H / ph)
  const fitted = [pw * k, pw * k, ph * k, ph * k]
  const sides = [W, W, H, H]
  return crops.map((c, i) => {
    const s = Math.min(1, Math.max(0, c))
    return s > 0 ? Math.min(1, Math.max(0, ((sides[i]! - fitted[i]!) / 2 + s * fitted[i]!) / sides[i]!)) : 0
  }) as [number, number, number, number]
}

/** How long before a plain cut what comes after it is made ready, in real seconds: loading a clip and showing its first
 *  frame takes 60 to 80 ms, on a PC four times slower up to 1.6 s (measured). */
const AHEAD_SEC = 2
/** At most this many pictures and sounds wait for the cuts after the next one; the next one has all it needs. */
const MAX_AHEAD = 6

/** The frames of the cuts ahead whose clips are made ready now (`cutLayers`), the next one first: those played within
 *  `AHEAD_SEC` at `rate`, before `to`, where playback ends or goes back. */
export function cutsAhead(frame: number, rate: number, to: number, src: LayerSource = useStudio.getState()): number[] {
  const { project, sequences, currentSequence } = src
  if (!project || !currentSequence || !sequences.has(currentSequence)) return []
  let all: Layer[]
  try {
    // (A quarter of the window, so that it is not resolved again on every frame; at 4x and more less time is seen ahead.)
    all = windowLayers(project, sequences, currentSequence, frame, Math.round((WINDOW_SEC / 4) * project.fps))
  } catch {
    return []
  }
  const last = Math.min(frame + AHEAD_SEC * project.fps * rate, to - 1)
  // A clip's picture and its sound are one element.
  const begin = new Map<number, Set<string>>()
  for (const l of all) if ('file' in l.source && l.start > frame && l.start <= last) begin.set(l.start, (begin.get(l.start) ?? new Set()).add(l.itemId))
  const out: number[] = []
  let waiting = 0
  for (const [at, { size }] of [...begin].sort((a, b) => a[0] - b[0])) {
    if (out.length && waiting + size > MAX_AHEAD) break
    out.push(at)
    waiting += size
  }
  return out
}

/** What plays or shows a file at `frame`, where a cut is. */
export type MediaLayer = Extract<PlayerLayer, { type: 'video' | 'audio' | 'image' }>
export const cutLayers = (frame: number, src: LayerSource = useStudio.getState()): MediaLayer[] =>
  layersAt(frame, src).filter((l): l is MediaLayer => l.type === 'video' || l.type === 'audio' || l.type === 'image')

export function layersAt(frame: number, src: LayerSource = useStudio.getState()): PlayerLayer[] {
  const { project, sequences, currentSequence } = src
  if (!project || !currentSequence || !sequences.has(currentSequence)) return []
  const { fps, width: W, height: H } = project
  let all: Layer[]
  try {
    all = windowLayers(project, sequences, currentSequence, frame)
  } catch {
    return [] // dangling asset / sequence cycle: show nothing rather than crash the preview
  }
  const active = all.filter((l) => l.start <= frame && frame < l.end)
  // A picture that stands still past its footage does not carry its sound (which may have more): that plays by itself.
  const videoItems = new Set(active.filter((l) => l.kind === 'video' && !heldAt(l, frame, fps)).map((l) => l.itemId))
  const out: PlayerLayer[] = []
  for (const l of active) {
    const s = l.source
    if ('file' in s) {
      const a = assetLayer(l, s, frame, src, all, videoItems)
      if (a) out.push(a)
      continue
    }
    const base = placed(l, frame)
    if ('scene' in s) {
      out.push({ ...base, type: 'scene', picture: { w: W, h: H }, bounds: boundsOf(base.values, W, H, W, H), src: s.scene, props: s.props, sceneFrame: sceneFrameAt(l, s.inSec, frame, fps), duration: s.durationFrames ?? Math.round(s.inSec * fps) + (l.end - l.start) })
    } else if ('region' in s) {
      const r = s.region
      out.push({ ...base, type: 'blur', picture: null, bounds: { x: r.x / W, y: r.y / H, w: r.w / W, h: r.h / H }, effect: s.effect, strength: s.strength })
    } else if ('beneath' in s) {
      out.push({ ...base, type: 'adjustment', picture: null, bounds: null })
    } else {
      const y = base.values.y + captionShift(project, sequences, currentSequence, l)
      out.push({ ...base, values: { ...base.values, y }, type: 'caption', picture: null, bounds: null, text: s.text, style: s.style, ...(s.look ? { look: s.look } : {}), ...(s.words ? { spoken: { words: s.words.map((w) => w.text), at: wordAt(s.words, frame) } } : {}) })
    }
  }
  return withAdjustments(out, W, H)
}

/** Frame count of a sequence (end of its last item; a clip with speed ends after its `duration`), used to stop
 *  playback at the end. */
export function sequenceEnd(seq: Sequence | undefined): number {
  let end = 0
  for (const t of seq?.tracks ?? []) for (const it of t.items) end = Math.max(end, itemEnd(it))
  return end
}
