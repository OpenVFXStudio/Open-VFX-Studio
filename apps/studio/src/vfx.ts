// VFX actions the studio takes (spec: Open-VFX-Studio-dev specs/2026-12-07-vfx-compositing-design.md). Positions are
// 0..1 of the output frame; the core maps them onto the clip's picture.
import type { FrameValues } from '@ovs/project/values'
import { api } from './api'
import { plainError } from './errors'
import { t } from './i18n'
import { HUMAN, useStudio, type FrameBox, type PickTarget, type VfxPick } from './store'

export type { PickPoint, PickTarget } from './store'

/** A clip's place at the frame picked on: its values there (`clipValuesAt`: keys and preset channels worked out) and
 *  its flips. Width/height scale, anchor and crop default to none. */
type Place = Pick<FrameValues, 'x' | 'y' | 'scale' | 'rotation'> &
  Partial<Pick<FrameValues, 'scaleX' | 'scaleY' | 'anchorX' | 'anchorY' | 'cropLeft' | 'cropRight' | 'cropTop' | 'cropBottom'>> & { flipX?: boolean; flipY?: boolean }

const fail = (e: unknown) => useStudio.getState().showToast(plainError(e, t()))

const timelineSec = () => {
  const s = useStudio.getState()
  return s.playhead / (s.project?.fps ?? 30)
}

/**
 * Where a point of the output frame (0..1, what the preview shows) falls on a clip's picture (0..1 of the source
 * picture), or null when it is not on it or is cropped away. Placed as `placeStyle` and the render draw it: the
 * picture is flipped, cropped, fitted into the W×H frame (contain), turned clockwise and scaled by scale·scaleX,
 * scale·scaleY about its anchor, centred and moved by x/y (project pixels). The core's `vfx::geometry::to_source` is
 * the same sum, to reach source pixels.
 */
export function clipPoint(pt: { x: number; y: number }, p: Place, W: number, H: number, aw: number, ah: number): { x: number; y: number } | null {
  const fit = Math.min(W / aw, H / ah)
  const bw = aw * fit
  const bh = ah * fit
  const sx = p.scale * (p.scaleX ?? 1)
  const sy = p.scale * (p.scaleY ?? 1)
  if (!(bw > 0 && bh > 0) || sx === 0 || sy === 0) return null
  const ax = p.anchorX ?? 0
  const ay = p.anchorY ?? 0
  // Drawn at centre + anchor + S·R·(q − anchor), q from the picture's centre: undo the scale, then the turn.
  const dx = (pt.x * W - (W / 2 + p.x + ax)) / sx
  const dy = (pt.y * H - (H / 2 + p.y + ay)) / sy
  const a = (p.rotation * Math.PI) / 180
  // Undo a clockwise turn (y points down).
  const u = (dx * Math.cos(a) + dy * Math.sin(a) + ax) / bw + 0.5
  const v = (-dx * Math.sin(a) + dy * Math.cos(a) + ay) / bh + 0.5
  // The crop cuts the shown (flipped) picture.
  const c = (f: number | undefined) => Math.min(1, Math.max(0, f ?? 0))
  const e = 1e-9
  const on = u >= c(p.cropLeft) - e && u <= 1 - c(p.cropRight) + e && v >= c(p.cropTop) - e && v <= 1 - c(p.cropBottom) + e
  if (!on) return null
  const x = Math.min(1, Math.max(0, u))
  const y = Math.min(1, Math.max(0, v))
  return { x: p.flipX ? 1 - x : x, y: p.flipY ? 1 - y : y }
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
  useStudio.setState({ vfxPick: { item, session: null, mask: null, atSec, attempt, queued: null } })
  let r: Pick<VfxPick, 'frame' | 'steadied'> & { session: string }
  try {
    r = await api.post<typeof r>('/api/vfx/pick/start', { item, sequence: s.currentSequence, atSec })
  } catch (e) {
    if (useStudio.getState().vfxPick?.attempt === attempt) useStudio.setState({ vfxPick: null })
    throw e
  }
  const now = useStudio.getState().vfxPick
  if (now?.attempt !== attempt) {
    // Left while SAM loaded: its engine stops.
    void stopEngine(r.session)
    return
  }
  useStudio.setState({ vfxPick: { ...now, session: r.session, frame: r.frame, steadied: r.steadied, queued: null } })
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

/** The last engine that was told to stop. */
let ended: { session: string; done: Promise<unknown> } | null = null
function stopEngine(session: string): Promise<unknown> {
  if (ended?.session !== session) ended = { session, done: api.post('/api/vfx/pick/stop', { session }).catch(() => undefined) }
  return ended.done
}
// Whatever takes the tool away (another timeline, another project, another clip): its model leaves the graphics card.
useStudio.subscribe((s, was) => {
  const [session, next] = [was.vfxPick?.session, s.vfxPick?.session]
  if (session === next) return
  if (next) ended = null
  if (session) void stopEngine(session)
})

/** Closes the Select tool (the core stops its engine). */
export async function endPick(): Promise<void> {
  const p = useStudio.getState().vfxPick
  useStudio.setState({ vfxPick: null })
  if (p?.session) await stopEngine(p.session)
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
