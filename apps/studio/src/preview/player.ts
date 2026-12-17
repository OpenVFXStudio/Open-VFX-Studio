// Preview player model. `layersAt(frame)` is the pure part: which DOM layers are active at a frame, in z order,
// with project-relative media paths (the component maps them to /media URLs with the media token, R25).
// The preview may differ from the final render (spec): proxies, CSS compositing, no captions styling.
import { resolveTimeline, type Layer, type LayerMask } from '@ovs/project/resolve'
import { layerValuesAt } from '@ovs/project/values'
import { plainValue, type Project, type Sequence } from '@ovs/project'
import { useStudio } from '../store'

export type Bounds = { x: number; y: number; w: number; h: number }
/** Which file of an asset a layer plays: the proxy when there is one, else the original (I2: served by asset id). */
/** version: the proxy's height when it was made, so a proxy made again (the project's height) loads under a new URL. */
type AssetRef = { assetId: string; variant: 'original' | 'proxy'; version: string }
type Common = { itemId: string; z: number; start: number; end: number; transform: Layer['transform']; /** Normalized (0..1) on-screen box, null = whole frame. */ bounds: Bounds | null }
/** A clip's mask (the preview plays a masked proxy made by the core) and the clip this one is a linked copy of. */
type Masked = { mask?: LayerMask; linkedTo?: string; /** The clip's sound is off (\`audio: false\`): its video plays muted. */ silent?: boolean }
export type PlayerLayer =
  | (Common & AssetRef & Masked & { type: 'video'; path: string; mediaSec: number; volume: number; hasAudio: boolean })
  | (Common & AssetRef & Masked & { type: 'image'; path: string })
  | (Common & AssetRef & { type: 'audio'; path: string; mediaSec: number; volume: number })
  | (Common & { type: 'scene'; src: string; props: Record<string, unknown>; sceneFrame: number; /** Item length in frames (the scene's durationInFrames). */ duration: number })
  | (Common & { type: 'caption'; text: string; style: string })
  /** A blur item: `bounds` is its rectangle (0..1 of the frame); what is beneath it is blurred or pixelated. */
  | (Common & { type: 'blur'; bounds: Bounds; effect: 'blur' | 'pixelate'; /** Project pixels. */ strength: number })

export type LayerSource = { project: Project | null; sequences: Map<string, Sequence>; currentSequence: string | null }

/** Seconds of timeline resolved around the playhead; the window is reused while the playhead stays inside it. */
const WINDOW_SEC = 10

export const dbToVolume = (db: number): number => Math.min(1, Math.max(0, 10 ** (db / 20)))
/** How far playing media may run from the playhead before it is re-seeked. The playhead moves in whole frames while
 *  media time runs smoothly, so they are a frame or two apart all the time; every re-seek of playing sound is an
 *  audible click, and re-seeking on one frame made the preview crackle. */
const PLAY_DRIFT_SEC = 0.15
/** A playing <audio>/<video> is only re-seeked when it has really drifted: by more than 0.15 s, or a frame if longer. */
export const needsResync = (current: number, target: number, fps: number): boolean =>
  Math.abs(current - target) > Math.max(PLAY_DRIFT_SEC, 1 / fps)
/** A linked copy (Subject on top) is moved onto its original's time when they drift apart by more than half a frame. */
export const followLinked = (copy: number, original: number, fps: number): number | null => (Math.abs(copy - original) > 0.5 / fps ? original : null)

/** Item id → the clip it is a linked copy of, and whether its sound is off, per sequence object. */
const links = new WeakMap<Sequence, Map<string, { linkedTo?: string; silent: boolean }>>()
function clipInfo(seq: Sequence | undefined, itemId: string): { linkedTo?: string; silent: boolean } | undefined {
  if (!seq) return undefined
  let m = links.get(seq)
  if (!m) {
    m = new Map()
    for (const t of seq.tracks)
      for (const i of t.items) if (i.type === 'clip' && (i.linkedTo || i.audio === false)) m.set(i.id, { linkedTo: i.linkedTo, silent: i.audio === false })
    links.set(seq, m)
  }
  return m.get(itemId)
}

let memo: { project: Project; sequences: Map<string, Sequence>; seq: string; lo: number; hi: number; layers: Layer[] } | null = null

function windowLayers(project: Project, sequences: Map<string, Sequence>, seq: string, frame: number): Layer[] {
  if (memo && memo.project === project && memo.sequences === sequences && memo.seq === seq && frame >= memo.lo && frame < memo.hi) return memo.layers
  const half = Math.round((WINDOW_SEC * project.fps) / 2)
  const lo = Math.max(0, frame - half)
  const hi = frame + half
  const layers = resolveTimeline(project, sequences, seq, { start: lo, end: hi })
  memo = { project, sequences, seq, lo, hi, layers }
  return layers
}

/** Where a layer's box sits on the W×H frame (CSS, % of the frame): centred, scaled, moved by the transform's pixel x/y
 *  and turned (matches the render graph); its picture fills it with `object-fit: contain`. */
export function placeStyle(t: Layer['transform'], W: number, H: number): { position: 'absolute'; left: string; top: string; width: string; height: string; transform: string } {
  return {
    position: 'absolute',
    left: `${50 + (plainValue(t.x) / W) * 100}%`,
    top: `${50 + (plainValue(t.y) / H) * 100}%`,
    width: `${plainValue(t.scale) * 100}%`,
    height: `${plainValue(t.scale) * 100}%`,
    transform: `translate(-50%, -50%) rotate(${plainValue(t.rotation)}deg)`,
  }
}

/** Fit a w x h source inside the frame scaled by `scale`, centred at the frame centre plus (x, y) pixels. */
function boundsOf(t: Layer['transform'], aw: number, ah: number, W: number, H: number): Bounds {
  const sc = plainValue(t.scale)
  const tx = plainValue(t.x)
  const ty = plainValue(t.y)
  const fit = Math.min((W * sc) / aw, (H * sc) / ah)
  const bw = aw * fit
  const bh = ah * fit
  return { x: (W / 2 + tx - bw / 2) / W, y: (H / 2 + ty - bh / 2) / H, w: bw / W, h: bh / H }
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
  for (const l of all) {
    const s = l.source
    if (!('scene' in s) || (l.start <= frame && frame < l.end)) continue
    const at = frame < l.start ? l.start : l.end - 1
    out.push({
      itemId: l.itemId, z: l.z, start: l.start, end: l.end, transform: l.transform, type: 'scene', bounds: boundsOf(l.transform, W, H, W, H),
      src: s.scene, props: s.props, sceneFrame: Math.round(s.inSec * fps) + (at - l.start), duration: s.durationFrames ?? Math.round(s.inSec * fps) + (l.end - l.start),
      gap: Math.abs(at - frame),
    })
  }
  return out
    .sort((a, b) => a.gap - b.gap)
    .slice(0, STANDBY_SCENES)
    .map(({ gap: _gap, ...l }) => l)
}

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
  const videoItems = new Set(active.filter((l) => l.kind === 'video').map((l) => l.itemId))
  const out: PlayerLayer[] = []
  for (const l of active) {
    const base = { itemId: l.itemId, z: l.z, start: l.start, end: l.end, transform: l.transform }
    const s = l.source
    if ('file' in s) {
      const path = s.proxy ?? s.file
      const made = s.proxy ? project.assets[s.assetId]?.meta?.proxyHeight : undefined
      const ref: AssetRef = { assetId: s.assetId, variant: s.proxy ? 'proxy' : 'original', version: made == null ? '' : String(made) }
      const mediaSec = s.inSec + (frame - l.start) / fps
      // A keyed volume follows the playhead (the render ramps it every 10 ms; the preview sets it per frame).
      const volume = dbToVolume(layerValuesAt(l, frame).volumeDb)
      if (l.kind === 'audio') {
        if (videoItems.has(l.itemId)) continue // the <video> element carries its own audio
        out.push({ ...base, ...ref, type: 'audio', bounds: null, path, mediaSec, volume })
        continue
      }
      const asset = project.assets[s.assetId]
      const bounds = boundsOf(l.transform, asset?.width ?? W, asset?.height ?? H, W, H)
      // Outside its mask's range a masked clip keeps nothing (as in the render).
      if (l.mask && s.assetKind !== 'image' && (mediaSec < l.mask.fromSec || mediaSec >= l.mask.toSec)) continue
      const extra: Masked = { ...(l.mask ? { mask: l.mask } : {}) }
      const info = clipInfo(sequences.get(currentSequence), l.itemId)
      if (info?.linkedTo) extra.linkedTo = info.linkedTo
      if (info?.silent) extra.silent = true
      if (s.assetKind === 'image') out.push({ ...base, ...extra, assetId: s.assetId, variant: 'original', version: '', type: 'image', bounds, path: s.file })
      else out.push({ ...base, ...ref, ...extra, type: 'video', bounds, path, mediaSec, volume, hasAudio: s.hasAudio })
    } else if ('scene' in s) {
      out.push({ ...base, type: 'scene', bounds: boundsOf(l.transform, W, H, W, H), src: s.scene, props: s.props, sceneFrame: Math.round(s.inSec * fps) + (frame - l.start), duration: s.durationFrames ?? Math.round(s.inSec * fps) + (l.end - l.start) })
    } else if ('region' in s) {
      const r = s.region
      out.push({ ...base, type: 'blur', bounds: { x: r.x / W, y: r.y / H, w: r.w / W, h: r.h / H }, effect: s.effect, strength: s.strength })
    } else {
      out.push({ ...base, type: 'caption', bounds: null, text: s.text, style: s.style })
    }
  }
  return out
}
