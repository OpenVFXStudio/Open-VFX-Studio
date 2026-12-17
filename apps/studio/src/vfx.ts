// VFX actions the studio takes (spec: Open-VFX-Studio-dev specs/2026-12-07-vfx-compositing-design.md). Positions are
// 0..1 of the output frame; the core maps them onto the clip's picture.
import type { FrameValues } from '@ovs/project/values'
import { api, ApiError } from './api'
import { HUMAN, useStudio, type FrameBox, type PickTarget } from './store'

export type { PickPoint, PickTarget } from './store'

/** A clip's place at the frame picked on (its values there, keys worked out): the fields the core's picking geometry
 *  (`vfx::geometry`) knows. */
type Transform = Pick<FrameValues, 'x' | 'y' | 'scale' | 'rotation'>

const fail = (e: unknown) => useStudio.getState().showToast(e instanceof ApiError ? e.error.message : e instanceof Error ? e.message : String(e))

const timelineSec = () => {
  const s = useStudio.getState()
  return s.playhead / (s.project?.fps ?? 30)
}

/**
 * Where a point of the output frame (0..1, what the preview shows) falls on a clip's picture (0..1 of the picture), or
 * null when it is not on it. The picture is fitted into the W×H frame (contain) times its scale, centred, moved by x/y
 * (project pixels) and turned clockwise by its rotation, as the preview and the render place it (the core's
 * `vfx::geometry::to_source` does the same to reach source pixels).
 */
export function clipPoint(pt: { x: number; y: number }, tr: Transform, W: number, H: number, aw: number, ah: number): { x: number; y: number } | null {
  const fit = Math.min((W * tr.scale) / aw, (H * tr.scale) / ah)
  const dw = aw * fit
  const dh = ah * fit
  if (!(dw > 0 && dh > 0)) return null
  const px = pt.x * W - (W / 2 + tr.x)
  const py = pt.y * H - (H / 2 + tr.y)
  const a = (tr.rotation * Math.PI) / 180
  // Undo a clockwise turn (y points down).
  const x = px * Math.cos(a) + py * Math.sin(a)
  const y = -px * Math.sin(a) + py * Math.cos(a)
  const u = x / dw + 0.5
  const v = y / dh + 0.5
  const e = 1e-9
  return u >= -e && u <= 1 + e && v >= -e && v <= 1 + e ? { x: Math.min(1, Math.max(0, u)), y: Math.min(1, Math.max(0, v)) } : null
}

/** Each start of the Select tool is numbered: a start the person left (Cancel, Escape, another clip) is let go. */
let attempts = 0

/** Opens the Select tool on a clip at the playhead. The tool shows at once and takes clicks while the core loads SAM
 * (a click made then is sent when it is ready). Errors go to the caller (the VFX tab offers the install when SAM is
 * missing). */
export async function startPick(item: string): Promise<void> {
  const s = useStudio.getState()
  const atSec = timelineSec()
  const attempt = ++attempts
  if (s.vfxPick?.session) void api.post('/api/vfx/pick/stop', { session: s.vfxPick.session }).catch(() => undefined)
  useStudio.setState({ vfxPick: { item, session: null, mask: null, atSec, attempt, queued: null } })
  let r: { session: string; frame?: string }
  try {
    r = await api.post<{ session: string; frame?: string }>('/api/vfx/pick/start', { item, sequence: s.currentSequence, atSec })
  } catch (e) {
    if (useStudio.getState().vfxPick?.attempt === attempt) useStudio.setState({ vfxPick: null })
    throw e
  }
  const now = useStudio.getState().vfxPick
  if (now?.attempt !== attempt) {
    // Left while SAM loaded: its engine stops.
    void api.post('/api/vfx/pick/stop', { session: r.session }).catch(() => undefined)
    return
  }
  useStudio.setState({ vfxPick: { ...now, session: r.session, frame: r.frame, queued: null } })
  if (now.queued) await pickAt(now.queued)
}

/** One click or box: the mask picture of what is picked so far. While SAM loads it waits (the latest one is kept). */
export async function pickAt(target: PickTarget): Promise<void> {
  const p = useStudio.getState().vfxPick
  if (!p) return
  if (!p.session) {
    useStudio.setState({ vfxPick: { ...p, queued: target } })
    return
  }
  try {
    const r = await api.post<{ mask: string }>('/api/vfx/pick/point', { session: p.session, target })
    const now = useStudio.getState().vfxPick
    if (now?.session === p.session) {
      useStudio.setState({ vfxPick: { ...now, mask: r.mask }, vfxTarget: { item: p.item, target, atSec: p.atSec, from: 'pick' } })
    }
  } catch (e) {
    fail(e)
  }
}

/** Closes the Select tool (the core stops its engine). */
export async function endPick(): Promise<void> {
  const p = useStudio.getState().vfxPick
  useStudio.setState({ vfxPick: null })
  if (p?.session) await api.post('/api/vfx/pick/stop', { session: p.session }).catch(() => undefined)
}

/** Cancel (or Escape): closes the Select tool and forgets what it picked (Remove object no longer acts on it). */
export async function cancelPick(): Promise<void> {
  if (useStudio.getState().vfxTarget?.from === 'pick') useStudio.setState({ vfxTarget: null })
  await endPick()
}

/** Follows what was picked through the whole clip: the mask job (it lands on the clip). */
export async function trackPick(target: PickTarget): Promise<void> {
  const p = useStudio.getState().vfxPick
  if (!p) return
  try {
    const s = useStudio.getState()
    // From the frame that was picked on, even if the playhead moved since.
    await api.post('/api/vfx/mask', { item: p.item, sequence: s.currentSequence, target, method: 'select', atSec: p.atSec, actor: HUMAN })
    await endPick()
  } catch (e) {
    fail(e)
  }
}

/** Remove object on what the VFX tab holds for the clip (the picked subject or the chosen found object): the core's
 * removal job (the same one the agent's remove_object starts). The Select tool closes (its SAM makes room). Errors go
 * to the caller (the VFX tab says it started, or offers a missing model). */
export async function removeTarget(item: string): Promise<void> {
  const s = useStudio.getState()
  const v = s.vfxTarget
  if (!v || v.item !== item) return
  await api.post('/api/vfx/remove-object', { item, sequence: s.currentSequence, target: v.target, atSec: v.atSec, actor: HUMAN })
  useStudio.setState({ vfxTarget: null, vfxShow: null })
  if (useStudio.getState().vfxPick) await endPick()
}

/** The box a found object's thumbnail shows: the object's box widened to the thumbnail's shape around its middle, as
 * a CSS background (the found picture, `fw`×`fh`) scaled and moved so that box fills the `bw`×`bh` thumbnail. */
export function cropStyle(crop: FrameBox, fw: number, fh: number, bw: number, bh: number): { backgroundSize: string; backgroundPosition: string } {
  const r2 = (n: number) => Math.round(n * 100) / 100
  // The object's box in the picture's pixels, at least a few pixels big.
  const w = Math.max(crop.w * fw, 4)
  const h = Math.max(crop.h * fh, 4)
  const cx = (crop.x + crop.w / 2) * fw
  const cy = (crop.y + crop.h / 2) * fh
  // Widen to the thumbnail's shape (the whole object shows, with a little room around it).
  const k = Math.min(bw / (w * 1.15), bh / (h * 1.15))
  const scale = Math.max(k, Math.min(bw / fw, bh / fh))
  const left = Math.min(0, Math.max(bw - fw * scale, bw / 2 - cx * scale))
  const top = Math.min(0, Math.max(bh - fh * scale, bh / 2 - cy * scale))
  return { backgroundSize: `${r2(fw * scale)}px ${r2(fh * scale)}px`, backgroundPosition: `${r2(left) || 0}px ${r2(top) || 0}px` }
}
