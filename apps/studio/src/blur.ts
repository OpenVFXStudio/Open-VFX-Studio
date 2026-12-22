// Blur items (spec Open-VFX-Studio-dev specs/2026-12-12-hide-track-blur-area-design.md): where a new one goes and the ops
// that place it. The agent's add_blur uses the same track rule (crates/ovs-tools/src/timeline.rs `blur_track`, `new_track`).
import { itemEnd, newId, type BlurItem, type BlurRegion, type Op, type Project, type Track } from '@ovs/project'

/** A new blur's strength (project pixels). */
export const DEFAULT_STRENGTH = 20

/**
 * The first video track above every video track with something in frames [lo, hi) that is itself free there, not locked
 * and not hidden; null when there is none.
 */
export function blurTrack(tracks: readonly Track[], lo: number, hi: number): string | null {
  const busy = (t: Track) => t.items.some((it) => it.start < hi && itemEnd(it) > lo)
  let from = 0
  tracks.forEach((t, i) => {
    if (t.kind === 'video' && busy(t)) from = i + 1
  })
  return tracks.slice(from).find((t) => t.kind === 'video' && !t.locked && !t.muted && !busy(t))?.id ?? null
}

/** The middle of the frame, a quarter of its width and height. */
export function middleRegion(project: Pick<Project, 'width' | 'height'>): BlurRegion {
  const { width: W, height: H } = project
  return { x: Math.round((W * 3) / 8), y: Math.round((H * 3) / 8), w: Math.round(W / 4), h: Math.round(H / 4) }
}

/** Ops that put a blur item over frames [start, start + duration), and the new item's id. A new track goes right after the
 *  last video track: in front of every picture, behind the captions. */
export function addBlurOps(
  sequence: string,
  tracks: readonly Track[],
  at: { start: number; duration: number },
  region: BlurRegion,
  kind: BlurItem['kind'],
  trackName: string,
): { ops: Op[]; id: string } {
  const ops: Op[] = []
  let track = blurTrack(tracks, at.start, at.start + at.duration)
  if (!track) {
    track = newId('t')
    ops.push({ op: 'addTrack', sequence, kind: 'video', name: trackName, id: track })
    const at = tracks.reduce((n, t, i) => (t.kind === 'video' ? i + 1 : n), 0)
    if (at < tracks.length) ops.push({ op: 'moveTrack', sequence, track, index: at })
  }
  const id = newId('i')
  ops.push({ op: 'addItem', sequence, track, item: { id, type: 'blur', start: at.start, duration: at.duration, region, kind, strength: DEFAULT_STRENGTH } })
  return { ops, id }
}

/** A rectangle kept inside a W x H frame, on whole pixels, at least 1 x 1. */
export function clampRegion(r: BlurRegion, W: number, H: number): BlurRegion {
  const w = Math.max(1, Math.min(W, Math.round(r.w)))
  const h = Math.max(1, Math.min(H, Math.round(r.h)))
  return { x: Math.max(0, Math.min(W - w, Math.round(r.x))), y: Math.max(0, Math.min(H - h, Math.round(r.y))), w, h }
}
