// The pointer on the keyframe graph: picking keys (click, Ctrl / Shift click, a box), dragging them and their handles,
// scrolling with the middle button. What a drag would do is a plan (plan.ts) worked out anew from where it began at every
// move and drawn in place of the keys; it is applied once, when the pointer lets go.
import { useCallback, useEffect, useRef, useState } from 'react'
import { itemEnd, type Marker } from '@ovs/project'
import { agentBusy, useStudio } from '../store'
import { frameAt, type View } from '../timeline/hitTest'
import { boxed, dots, grips, handleAt, lineAt, nearest, PAD_PX, scrolled, shownAt, spanOf, type KeyDot, type Plot, type Span, type Spans } from './geometry'
import { addKey, isPicked, keysOf, mergePicks, moveKeys, setHandle, togglePick, type Picked, type Planned, type Side } from './plan'
import { applyKeys, pickKeys, type Found } from './state'
import type { Line } from './values'

/** How far the pointer goes before a key leaves its frame, and its value: a small slip changes neither. */
const FREE_PX = 4
const SNAP_PX = 7

interface At {
  x: number
  y: number
}
type Press = At & { pointer: number; x0: number; y0: number; alt: boolean; shift: boolean; free: { x: boolean; y: boolean } } & (
    | { kind: 'keys'; dot: KeyDot; picked: Picked; reduce: Picked | null }
    | { kind: 'handle'; line: string; f: number; side: Side }
    | { kind: 'box'; keep: Picked; before: Picked }
    | { kind: 'pan'; view: View; spans: Spans }
  )

/** The key in hand (or whose handle is), for the words beside the pointer. */
export interface InHand {
  line: string
  f: number
  x: number
  y: number
}
export interface PlotDrag {
  /** What the drag would leave; null while nothing is dragged. */
  plan: Planned | null
  box: { x: number; y: number; w: number; h: number } | null
  hand: InHand | null
}
const IDLE: PlotDrag = { plan: null, box: null, hand: null }

/** A value rounded to what a pixel can tell apart. */
export const rounded = (shown: number, perPx: number): number => {
  const n = Math.floor(Math.log10(Math.max(1e-6, perPx)) + 1e-9)
  const q = 10 ** Math.abs(n)
  return n >= 0 ? Math.round(shown / q) * q : Math.round(shown * q) / q
}
/** Shown units a pixel. */
export const perPixel = (s: Span, h: number): number => (s.hi - s.lo) / Math.max(1, h - 2 * PAD_PX)

export interface PlotInput {
  found: Found
  /** The lines that show, the one in use first; as they are now, not as a drag would leave them. */
  lines: readonly Line[]
  plot: Plot
  picked: Picked
  markers: readonly Marker[]
  use(line: string): void
  setSpans(spans: Spans): void
  setView(next: (v: View) => View): void
}

export function usePlot(input: PlotInput) {
  const now = useRef(input)
  now.current = input
  const el = useRef<SVGSVGElement>(null)
  const press = useRef<Press | null>(null)
  const [drag, setDrag] = useState<PlotDrag>(IDLE)

  /** The frame a dragged key catches: the playhead, the clip's ends, markers and the other keys. */
  const snapped = (t: number, alt: boolean, mine: Picked): number => {
    const { lines, plot, found, markers } = now.current
    const st = useStudio.getState()
    if (alt || !st.snapping) return Math.round(t)
    const to = [st.playhead, found.item.start, itemEnd(found.item) - 1, ...markers.map((m) => m.at)]
    for (const l of lines) for (const d of dots(plot, l)) if (!isPicked(mine, l.id, d.f)) to.push(d.t)
    let best = Math.round(t)
    let near = SNAP_PX * plot.view.framesPerPx
    for (const x of to) {
      if (Math.abs(x - t) > near) continue
      near = Math.abs(x - t)
      best = Math.round(x)
    }
    return best
  }

  const planned = (p: Press): PlotDrag => {
    const { lines, plot } = now.current
    if (p.kind === 'box') return { plan: null, hand: null, box: { x: Math.min(p.x, p.x0), y: Math.min(p.y, p.y0), w: Math.abs(p.x - p.x0), h: Math.abs(p.y - p.y0) } }
    if (p.kind === 'pan' || !(p.free.x || p.free.y)) return IDLE
    const l = lines.find((x) => x.id === (p.kind === 'keys' ? p.dot.line : p.line))
    if (!l) return IDLE
    const perPx = perPixel(spanOf(plot, l), plot.h)
    if (p.kind === 'handle') {
      const h = handleAt(plot, l, p.f, p.side, p.x, p.y)
      if (!h) return IDLE
      const v = keysOf(l).find((k) => k.f === p.f)?.v ?? 0
      const to = p.shift ? 0 : rounded((v + h.v) * l.factor, perPx) / l.factor - v
      return { plan: setHandle(l, p.f, p.side, { x: Math.round(h.x * 1000) / 1000, v: to }, p.alt), box: null, hand: { line: l.id, f: p.f, x: p.x, y: p.y } }
    }
    // Shift: only along the way it went most.
    const across = Math.abs(p.x - p.x0) >= Math.abs(p.y - p.y0)
    const dt = p.free.x && !(p.shift && !across) ? snapped(p.dot.t + (p.x - p.x0) * plot.view.framesPerPx, p.alt, p.picked) - p.dot.t : 0
    const up = p.free.y && !(p.shift && across)
    const by = (x: Line): number => {
      if (!up) return 0
      const own = spanOf(plot, x)
      const d = shownAt(own, plot.h, p.y) - shownAt(own, plot.h, p.y0)
      if (x.scale !== l.scale) return rounded(d, perPixel(own, plot.h)) / x.factor
      const v = p.dot.v * l.factor
      return (rounded(v + d, perPx) - v) / x.factor
    }
    const plan = moveKeys(lines, p.picked, dt, by)
    const at = p.picked[l.id]?.indexOf(p.dot.f) ?? 0
    return { plan, box: null, hand: { line: l.id, f: plan.picked[l.id]?.[at] ?? p.dot.f, x: p.x, y: p.y } }
  }

  const stop = useCallback(() => {
    press.current = null
    setDrag(IDLE)
  }, [])
  const cancel = useCallback(() => {
    const p = press.current
    if (!p) return
    if (p.kind === 'box') pickKeys(now.current.found.item.id, p.before)
    if (p.kind === 'pan') {
      now.current.setSpans(p.spans)
      now.current.setView((v) => ({ ...v, startFrame: p.view.startFrame }))
    }
    stop()
  }, [stop])

  const follow = (p: Press) => {
    const { plot, lines, found, setSpans, setView } = now.current
    if (Math.abs(p.x - p.x0) >= FREE_PX) p.free.x = true
    if (Math.abs(p.y - p.y0) >= FREE_PX) p.free.y = true
    if (p.kind === 'pan') {
      setView((v) => ({ ...v, startFrame: p.view.startFrame - (p.x - p.x0) * v.framesPerPx }))
      return setSpans(Object.fromEntries(Object.entries(p.spans).map(([k, s]) => [k, scrolled(s, plot.h, p.y0 - p.y)])))
    }
    if (p.kind === 'box') pickKeys(found.item.id, mergePicks(p.keep, boxed(plot, lines, { x: p.x0, y: p.y0 }, p)))
    setDrag(planned(p))
  }

  const local = (e: { clientX: number; clientY: number }): At => {
    const r = el.current!.getBoundingClientRect()
    return { x: e.clientX - r.left, y: e.clientY - r.top }
  }
  /** What is under a place: a handle's end, a key, a curve. */
  const under = (at: At) => {
    const { lines, plot, picked } = now.current
    const grip = nearest(lines.flatMap((l) => grips(plot, l, picked)), at.x, at.y)
    const dot = nearest(lines.flatMap((l) => dots(plot, l)), at.x, at.y)
    // A handle with no length lies on its key: the key is what is taken.
    if (grip && !(dot && Math.hypot(grip.x - dot.x, grip.y - dot.y) < 3)) return { grip, dot: null, line: null }
    return { grip: null, dot, line: dot ? null : lineAt(plot, lines, at.x, at.y) }
  }

  const onPointerDown = (e: React.PointerEvent) => {
    if (press.current) cancel()
    const { found, picked, use, plot } = now.current
    const at = local(e)
    const base = { ...at, x0: at.x, y0: at.y, pointer: e.pointerId, alt: e.altKey, shift: e.shiftKey, free: { x: false, y: false } }
    const begin = (p: Press) => {
      press.current = p
      try {
        el.current?.setPointerCapture?.(e.pointerId)
      } catch {
        /* not capturable */
      }
    }
    if (e.button === 1) {
      e.preventDefault()
      return begin({ ...base, kind: 'pan', view: plot.view, spans: plot.spans })
    }
    const more = e.shiftKey || e.ctrlKey || e.metaKey
    const { grip, dot, line } = under(at)
    const held = agentBusy(useStudio.getState())
    if (grip) {
      use(grip.line)
      if (e.button === 0 && !held) begin({ ...base, kind: 'handle', line: grip.line, f: grip.f, side: grip.side })
      return
    }
    if (dot) {
      use(dot.line)
      const was = isPicked(picked, dot.line, dot.f)
      const next = more && e.button === 0 ? togglePick(picked, dot.line, dot.f) : was ? picked : { [dot.line]: [dot.f] }
      if (next !== picked) pickKeys(found.item.id, next)
      if (e.button === 0 && !held && isPicked(next, dot.line, dot.f)) begin({ ...base, kind: 'keys', dot, picked: next, reduce: was && !more ? { [dot.line]: [dot.f] } : null })
      return
    }
    if (line) use(line.id)
    if (e.button !== 0) return
    if (!more) pickKeys(found.item.id, {})
    begin({ ...base, kind: 'box', keep: more ? picked : {}, before: picked })
  }
  const onPointerMove = (e: React.PointerEvent) => {
    const p = press.current
    if (!p) {
      const u = under(local(e))
      const c = u.grip || u.dot ? 'grab' : u.line ? 'pointer' : 'default'
      if (el.current && el.current.style.cursor !== c) el.current.style.cursor = c
      return
    }
    if (p.pointer !== e.pointerId) return
    Object.assign(p, local(e), { alt: e.altKey, shift: e.shiftKey })
    follow(p)
  }
  const onPointerUp = (e: React.PointerEvent) => {
    const p = press.current
    if (!p || p.pointer !== e.pointerId) return
    Object.assign(p, local(e), { alt: e.altKey, shift: e.shiftKey })
    const { found } = now.current
    if (p.kind === 'keys' && !p.free.x && !p.free.y) {
      if (p.reduce) pickKeys(found.item.id, p.reduce)
    } else if (p.kind === 'keys' || p.kind === 'handle') {
      const { plan } = planned(p)
      if (plan) applyKeys(found, plan)
    }
    stop()
  }
  /** On a curve: a key there, the motion as it was. Beside them: a key of the value in use at that place. */
  const onDoubleClick = (e: React.MouseEvent) => {
    const { found, lines, plot } = now.current
    const at = local(e)
    const u = under(at)
    const l = u.line ?? lines[0]
    if (u.dot || u.grip || !l || agentBusy(useStudio.getState())) return
    const t = Math.min(itemEnd(found.item) - 1, Math.max(found.item.start, Math.round(frameAt(plot.view, at.x))))
    const s = spanOf(plot, l)
    applyKeys(found, addKey(l, t, u.line ? undefined : rounded(shownAt(s, plot.h, at.y), perPixel(s, plot.h)) / l.factor))
  }

  // Escape gives a drag up; an agent that begins to work takes it out of the user's hand.
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (!press.current) return
      if (e.key === 'Escape') cancel()
      e.preventDefault()
      e.stopImmediatePropagation()
    }
    window.addEventListener('keydown', key, true)
    const off = useStudio.subscribe((s, was) => {
      if (agentBusy(s) && !agentBusy(was)) cancel()
    })
    return () => {
      window.removeEventListener('keydown', key, true)
      off()
    }
  }, [cancel])

  return { el, drag, handlers: { onPointerDown, onPointerMove, onPointerUp, onPointerCancel: cancel, onDoubleClick } }
}
