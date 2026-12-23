// What part of the timeline shows: its zoom and scroll, the canvas's size, the wheel and the scroll bars. A project (or
// another sequence) opens fitted to its length.
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import type { Track } from '@ovs/project'
import { fitFramesPerPx, RULER_H, xOf, zoomTo, zoomView, type View } from './hitTest'
import { rowsHeight, type Row } from './rows'
import { horizontalRange, verticalRange } from './scrollbars'
import { orbRoom, useOrb } from '../workspace/orbRoom'
import { useStudio } from '../store'
import { wheelMove, wheelZoom } from '../ui/wheel'

/** The canvas: CSS pixels, and screen pixels per CSS pixel (as the display really scales it, so lines stay sharp). */
export interface CanvasSize {
  w: number
  h: number
  dpr: number
}

export interface TimelineView {
  view: View
  size: CanvasSize
  setView(next: (v: View) => View): void
  /** Shows the whole timeline, from its start. */
  fit(): void
  /** A zoom in frames a pixel, the playhead staying where it is on the screen (the middle, when it is out of sight). */
  zoomTo(framesPerPx: number): void
  /** The same, `times` closer (below 1: wider). */
  zoomBy(times: number): void
  /** Scrolls the rows by `dy` pixels (a wheel over the headers). */
  scrollRows(dy: number): void
  /** The canvas's own box (the size follows it) and the two scroll bars. */
  canvas: RefObject<HTMLCanvasElement>
  hBar: RefObject<HTMLDivElement>
  vBar: RefObject<HTMLDivElement>
  hRange: { contentPx: number; leftPx: number }
  vRange: { contentPx: number; viewPx: number; topPx: number }
  onHScroll(): void
  onVScroll(): void
}

/** The first scroll of the rows: where they do not all fit, the line between picture and sound is in sight, a little
 *  below the middle, so the main video track and its sound show rather than the topmost overlays. */
export function firstScroll(rows: readonly Row[], viewPx: number, room = 0): number {
  const all = rowsHeight(rows) + room
  const divider = rows.find((r) => r.kind === 'divider')
  if (all <= viewPx || !divider) return 0
  const sound = all - divider.top
  const at = Math.max(viewPx * 0.6, viewPx - sound)
  return Math.round(Math.min(all - viewPx, Math.max(0, divider.top - at)))
}

/** `what`: the project and sequence shown (null while there is none); a new one is fitted. */
export function useTimelineView(what: string | null, tracks: readonly Track[], rows: readonly Row[], fps: number): TimelineView {
  const canvas = useRef<HTMLCanvasElement>(null)
  const hBar = useRef<HTMLDivElement>(null)
  const vBar = useRef<HTMLDivElement>(null)
  const [size, setSize] = useState<CanvasSize>({ w: 800, h: 220, dpr: 1 })
  /** The canvas has been measured (never in a page without layout). */
  const [measured, setMeasured] = useState(false)
  const [view, putView] = useState<View>({ startFrame: 0, framesPerPx: 1, scrollY: 0 })
  // The last row can be scrolled clear of the agent's orb, which floats over the timeline's end (workspace/orbRoom.ts).
  const orb = useOrb((s) => s.at)
  const box = canvas.current?.getBoundingClientRect()
  const room = box?.height ? orbRoom(box, orb, { w: window.innerWidth, h: window.innerHeight }) : 0
  const latest = useRef({ tracks, rows, fps, size, room })
  latest.current = { tracks, rows, fps, size, room }

  /** Every change of the view goes through here: the rows never scroll past their ends. */
  const setView = useCallback((next: (v: View) => View) => {
    putView((v) => {
      const n = next(v)
      const { rows, size, room } = latest.current
      const scrollY = Math.round(Math.min(Math.max(0, rowsHeight(rows) + room - Math.max(0, size.h - RULER_H)), Math.max(0, n.scrollY)))
      const startFrame = Math.max(0, n.startFrame)
      return n.framesPerPx === v.framesPerPx && startFrame === v.startFrame && scrollY === v.scrollY ? v : { ...n, startFrame, scrollY }
    })
  }, [])
  const fit = useCallback(() => {
    const { tracks, fps, size } = latest.current
    setView((v) => ({ ...v, startFrame: 0, framesPerPx: fitFramesPerPx(tracks, fps, size.w) }))
  }, [setView])

  const zoom = useCallback(
    (next: (v: View) => number) => {
      const { tracks, fps, size } = latest.current
      setView((v) => {
        const at = xOf(v, useStudio.getState().playhead)
        return zoomTo(v, next(v), at >= 0 && at <= size.w ? at : size.w / 2, fps, size.w, fitFramesPerPx(tracks, fps, size.w))
      })
    },
    [setView],
  )
  const zoomToFpp = useCallback((framesPerPx: number) => zoom(() => framesPerPx), [zoom])
  const zoomBy = useCallback((times: number) => zoom((v) => v.framesPerPx / times), [zoom])

  // The canvas fills its box; its picture has exactly as many pixels as the screen gives that box.
  useLayoutEffect(() => {
    const el = canvas.current
    if (!el || !el.clientWidth || !el.clientHeight) return
    const put = (w: number, h: number, dpr: number) => {
      setSize((s) => (s.w === w && s.h === h && s.dpr === dpr ? s : { w, h, dpr }))
      setMeasured(true)
    }
    const r = el.getBoundingClientRect()
    put(r.width, r.height, window.devicePixelRatio || 1)
    if (typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(([e]) => {
      if (!e || !e.contentRect.width || !e.contentRect.height) return
      const page = window.devicePixelRatio || 1
      const px = e.devicePixelContentBoxSize?.[0]
      const real = px ? px.inlineSize / e.contentRect.width : page
      // The box's own scale is the page's, up to a pixel's rounding; anything else (an emulated screen) is not a scale.
      put(e.contentRect.width, e.contentRect.height, Math.abs(real - page) < 0.05 ? real : page)
    })
    try {
      ro.observe(el, { box: 'device-pixel-content-box' })
    } catch {
      ro.observe(el)
    }
    return () => ro.disconnect()
  }, [])

  const fitted = useRef<string | null>(null)
  useLayoutEffect(() => {
    if (!measured || what === null || fitted.current === what) return
    fitted.current = what
    const { rows, size, room } = latest.current
    fit()
    setView((v) => ({ ...v, scrollY: firstScroll(rows, size.h - RULER_H, room) }))
  }, [measured, what, fit, setView])

  // Fewer or lower rows, or a taller timeline: what no longer scrolls that far comes back.
  useLayoutEffect(() => setView((v) => v), [rows, size, room, setView])

  // Ctrl+wheel zooms (8 px a frame out to an hour on the screen), a plain wheel scrolls the rows, Shift or a sideways
  // swipe the time. Needs a non-passive listener.
  useEffect(() => {
    const el = canvas.current
    if (!el) return
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const { size, fps, tracks } = latest.current
      const zoom = wheelZoom(e)
      setView((v) => {
        if (zoom !== null) return zoomView(v, zoom, e.offsetX, fps, size.w, fitFramesPerPx(tracks, fps, size.w))
        const { x, y } = wheelMove(e)
        return { ...v, startFrame: v.startFrame + x * v.framesPerPx, scrollY: v.scrollY + y }
      })
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [setView])
  const scrollRows = useCallback((dy: number) => setView((v) => ({ ...v, scrollY: v.scrollY + dy })), [setView])

  // The scroll bars follow the view (zoom, wheel, a drag), and moving a bar moves the view.
  const hRange = horizontalRange(view, tracks, size.w)
  const vRange = verticalRange(view, rowsHeight(rows) + room, size.h)
  useLayoutEffect(() => {
    const h = hBar.current
    if (h && Math.abs(h.scrollLeft - hRange.leftPx) >= 1) h.scrollLeft = hRange.leftPx
    const v = vBar.current
    if (v && Math.abs(v.scrollTop - vRange.topPx) >= 1) v.scrollTop = vRange.topPx
  }, [hRange.leftPx, hRange.contentPx, vRange.topPx, vRange.contentPx])
  const onHScroll = () => {
    const x = hBar.current?.scrollLeft ?? 0
    setView((v) => (Math.abs(x * v.framesPerPx - v.startFrame) < v.framesPerPx ? v : { ...v, startFrame: x * v.framesPerPx }))
  }
  const onVScroll = () => {
    const y = vBar.current?.scrollTop ?? 0
    setView((v) => (Math.abs(y - v.scrollY) < 1 ? v : { ...v, scrollY: y }))
  }

  return { view, size, setView, fit, zoomTo: zoomToFpp, zoomBy, scrollRows, canvas, hBar, vBar, hRange, vRange, onHScroll, onVScroll }
}
