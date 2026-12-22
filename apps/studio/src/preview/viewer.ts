// How the picture is looked at in the viewer: its zoom and pan, the safe areas, before and after, full screen. None of it
// is the project's: it never reaches the render. Only the safe areas are kept across restarts (kept.ts).
import type { Sequence } from '@ovs/project'
import { create } from 'zustand'
import { readKept, writeKept } from '../kept'

export interface Pan {
  /** How far the picture's middle is from the viewer's, in CSS pixels. */
  x: number
  y: number
}
export interface Size {
  w: number
  h: number
}

const SAFE_KEY = 'ovs.viewer.safeAreas'
/** The zooms to choose from; the wheel goes anywhere between the ends. 1: one pixel of the picture on one of the screen. */
export const ZOOMS = [0.25, 0.5, 1, 2, 4] as const
export const ZOOM = { min: 0.1, max: 8 }

interface Viewer {
  safe: boolean
  before: boolean
  /** null: fitted to the viewer. */
  zoom: number | null
  pan: Pan
  full: boolean
}
const FITTED = { zoom: null, pan: { x: 0, y: 0 } }
export const useViewer = create<Viewer>(() => ({ safe: readKept(SAFE_KEY) === 'on', before: false, full: false, ...FITTED }))

export function toggleSafeAreas(): void {
  const safe = !useViewer.getState().safe
  writeKept(SAFE_KEY, safe ? 'on' : 'off')
  useViewer.setState({ safe })
}
export const toggleBefore = (): void => useViewer.setState((v) => ({ before: !v.before }))
export const fitViewer = (): void => useViewer.setState(FITTED)

/** Full screen: the viewer covers the window, and the window the screen where it may. */
export function setFullScreen(full: boolean): void {
  useViewer.setState({ full })
  const page = document as Document & { fullscreenElement?: Element | null }
  if (full) void document.documentElement.requestFullscreen?.().catch(() => undefined)
  else if (page.fullscreenElement) void document.exitFullscreen?.().catch(() => undefined)
}
export const toggleFullScreen = (): void => setFullScreen(!useViewer.getState().full)

/** The zoom at which all of the picture shows. */
export const fitZoom = (area: Size, W: number, H: number): number => Math.min(area.w / W, area.h / H)

/** The picture covers the viewer as far as it can: its edge never comes further in than the viewer's. */
export function clampPan(pan: Pan, zoom: number, area: Size, W: number, H: number): Pan {
  const keep = (v: number, picture: number, room: number) => {
    const most = Math.max(0, (picture - room) / 2)
    return Math.min(most, Math.max(-most, v)) || 0
  }
  return { x: keep(pan.x, W * zoom, area.w), y: keep(pan.y, H * zoom, area.h) }
}

/** To another zoom, with the point at `at` (from the viewer's middle) staying where it is. */
export function zoomTo(from: { zoom: number; pan: Pan }, zoom: number, at: Pan, area: Size, W: number, H: number): { zoom: number; pan: Pan } {
  const to = Math.min(ZOOM.max, Math.max(ZOOM.min, zoom))
  const by = to / from.zoom
  return { zoom: to, pan: clampPan({ x: at.x - (at.x - from.pan.x) * by, y: at.y - (at.y - from.pan.y) * by }, to, area, W, H) }
}

const plainOf = new WeakMap<object, Map<string, Sequence>>()
/** The sequences as they are without the effects and colour of their clips and adjustment clips: what "before"
 *  shows. Masks, places, sound and speed
 *  stay, so it is the same cut. */
export function plainLooks(sequences: Map<string, Sequence>): Map<string, Sequence> {
  const kept = plainOf.get(sequences)
  if (kept) return kept
  const plain = new Map<string, Sequence>()
  for (const [id, seq] of sequences) {
    plain.set(id, {
      ...seq,
      tracks: seq.tracks.map((t) => ({
        ...t,
        items: t.items.map((i) => {
          if ((i.type !== 'clip' && i.type !== 'adjustment') || (i.effects === undefined && i.color === undefined)) return i
          const { effects: _effects, color: _color, ...rest } = i
          return rest
        }),
      })),
    })
  }
  plainOf.set(sequences, plain)
  return plain
}
