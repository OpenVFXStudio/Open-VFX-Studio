// The cutting-out tools on the preview's picture: a click that picks a key's colour, the drawing of a mask's shape, and
// the handles of the chosen one. A shape lies on its item's picture and goes where the item's transform puts it, so
// every place of the pointer goes back through that transform. A drag is one edit; the picture follows it live.
import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { itemEnd, type Shape, type ShapePoint } from '@ovs/project'
import { itemKeyFrame } from '@ovs/project/resolve'
import type { ShapeAt } from '@ovs/project/values'
import type { Found } from '../graph/state'
import { useT } from '../i18n'
import { penPath } from '../preview/shapes'
import { takesEscape } from '../preview/toolEscape'
import { agentBusy, useStudio } from '../store'
import { commandFor } from '../timeline/commands'
import { clipsBeneath, sampleAt } from './sample'
import { changed, fromBox, intoBox, newPen, newShape, onFrame, onPicture, placeOf, resized, shapeName, shapesNow, type Corner, type Pt, type ShapeNumber } from './shapes'
import { chooseShape, cutItem, setChroma, setPick, setShapes, setTool, useCut } from './state'
import '../styles/cut.css'

const CORNERS: Corner[] = ['nw', 'ne', 'se', 'sw']
/** How far a drag goes before it is one, how near the first point a click closes a pen shape, and how far the turning
 *  knob stands off the shape: pixels of the screen. */
export const MOVED_PX = 3
const CLOSE_PX = 10
export const KNOB_PX = 22

export function CutTools() {
  const tool = useCut((s) => s.tool)
  const chosen = useCut((s) => s.chosen)
  useStudio((s) => s.sequences)
  useStudio((s) => s.selection)
  const playhead = useStudio((s) => s.playhead)
  const busy = useStudio((s) => s.controlEdit !== null || s.vfxPick !== null)
  const f = cutItem(useStudio.getState())
  const id = f?.item.id
  // A tool is for the item it was taken up for.
  useEffect(() => {
    if (tool && tool.item !== id) setTool(null)
  }, [tool, id])
  useEffect(() => {
    if (!tool) return
    const onKey = (e: KeyboardEvent) => {
      if (takesEscape(e)) setTool(null)
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [tool])
  if (!f || busy || playhead < f.item.start || playhead >= itemEnd(f.item)) return null
  if (tool?.item === f.item.id) return tool.kind === 'pick' ? <PickColour found={f} grade={tool.for === 'grade'} /> : tool.shape === 'pen' ? <DrawPen found={f} /> : <DrawBox found={f} shape={tool.shape} />
  const shape = chosen?.item === f.item.id ? f.item.shapes?.find((s) => s.id === chosen.shape) : undefined
  return shape ? <Handles key={shape.id} found={f} shape={shape} /> : null
}

/** The overlay's own measure: where the pointer is on the frame, and how many project pixels one of the screen is. */
export function useFrame() {
  const ref = useRef<HTMLDivElement>(null)
  const project = useStudio((s) => s.project)!
  const { width: W, height: H } = project
  const at = (e: { clientX: number; clientY: number }): Pt => {
    const b = ref.current!.getBoundingClientRect()
    return { x: ((e.clientX - b.left) / (b.width || 1) - 0.5) * W, y: ((e.clientY - b.top) / (b.height || 1) - 0.5) * H }
  }
  const px = (): number => W / (ref.current?.getBoundingClientRect().width || W)
  const css = (p: Pt) => ({ left: `${(p.x / W + 0.5) * 100}%`, top: `${(p.y / H + 0.5) * 100}%` })
  const hold = (e: ReactPointerEvent) => {
    try {
      ref.current?.setPointerCapture?.(e.pointerId)
    } catch {
      /* not capturable */
    }
  }
  return { ref, W, H, at, px, css, hold }
}

/** A key that is for something else than the picture: a field, a menu, the agent's window, a dialog over it all. */
export const keyElsewhere = (e: KeyboardEvent, more = ''): boolean =>
  (e.target instanceof Element && e.target.closest(`input, textarea, select, [role="menu"], .agent-window${more}`) !== null) || document.querySelector('[aria-modal="true"]') !== null

/** Keys while something is drawn, before the timeline takes them for the clip or the project. `back`: one step back, false
 *  when there is nothing drawn yet (undo is the project's then). */
function useDrawKeys(back: () => boolean, close?: () => void): void {
  const now = useRef({ back, close })
  now.current = { back, close }
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (keyElsewhere(e)) return
      if (e.key === 'Delete' || e.key === 'Backspace') now.current.back()
      else if (e.key === 'Enter' && now.current.close) now.current.close()
      else if (commandFor(e)?.id !== 'undo' || !now.current.back()) return
      e.preventDefault()
      e.stopPropagation()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [])
}

const Hint = ({ text }: { text: string }) => (
  <p className="cut-says" role="status">
    {text}
  </p>
)

function PickColour({ found, grade }: { found: Found; grade: boolean }) {
  const m = useT()
  const { ref, W, H, at, css } = useFrame()
  const playhead = useStudio((s) => s.playhead)
  const [over, setOver] = useState<{ p: Pt; colour: string | null } | null>(null)
  const read = (e: { clientX: number; clientY: number }): { p: Pt; colour: string | null } => {
    const p = at(e)
    const stage = ref.current?.parentElement
    if (!stage) return { p, colour: null }
    // An adjustment clip has the picture beneath it.
    for (const item of found.item.type === 'adjustment' ? clipsBeneath(found, playhead) : [found.item]) {
      const q = onPicture(placeOf(item, playhead), p)
      const colour = q && sampleAt(stage, item, q, W, H)
      if (colour) return { p, colour }
    }
    return { p, colour: null }
  }
  return (
    <div
      ref={ref}
      data-testid="cut-pick"
      className="cut-tools"
      onPointerMove={(e) => setOver(read(e))}
      onPointerLeave={() => setOver(null)}
      onPointerDown={(e) => e.stopPropagation()}
      onClick={(e) => {
        const { colour } = read(e)
        if (!colour) return
        if (grade) setPick(found, colour)
        else setChroma(found, { color: colour })
        setTool(null)
      }}
    >
      {over?.colour && (
        <span className="cut-lens" style={{ ...css(over.p), background: over.colour }}>
          <b>{over.colour}</b>
        </span>
      )}
      <Hint text={over && !over.colour ? m.vfx.offClip : grade ? m.filters.oneColour.pickHint : m.cut.pickHint} />
    </div>
  )
}

/** Gives the item one more shape and chooses it. */
function addShape(found: Found, s: Shape): void {
  setTool(null)
  setShapes(found, [...(found.item.shapes ?? []), s])
  chooseShape(found.item.id, s.id)
  useCut.setState({ inHand: true })
}

/** Rectangle and ellipse: dragged from corner to corner; a click alone puts one of half the frame's size there. */
function DrawBox({ found, shape }: { found: Found; shape: 'rect' | 'ellipse' }) {
  const m = useT()
  const { ref, W, H, at, px, hold } = useFrame()
  const playhead = useStudio((s) => s.playhead)
  const from = useRef<Pt | null>(null)
  const [draft, setDraft] = useState<Shape | null>(null)
  useDrawKeys(() => {
    const had = from.current !== null
    from.current = null
    setDraft(null)
    return had
  })
  const place = placeOf(found.item, playhead)
  const make = (a: Pt, b: Pt, even: boolean): Shape | null => {
    let [p, q] = [onPicture(place, a), onPicture(place, b)]
    if (!p || !q) return null
    if (Math.hypot(b.x - a.x, b.y - a.y) < MOVED_PX * px()) {
      const mid = p
      p = { x: mid.x - W / 4, y: mid.y - H / 4 }
      q = { x: mid.x + W / 4, y: mid.y + H / 4 }
    } else if (even) {
      const side = Math.max(Math.abs(q.x - p.x), Math.abs(q.y - p.y))
      q = { x: p.x + side * (Math.sign(q.x - p.x) || 1), y: p.y + side * (Math.sign(q.y - p.y) || 1) }
    }
    return newShape(shape, p, q)
  }
  return (
    <div
      ref={ref}
      data-testid="cut-draw"
      className="cut-tools"
      onPointerDown={(e) => {
        if (e.button !== 0) return
        e.stopPropagation()
        from.current = at(e)
        hold(e)
      }}
      onPointerMove={(e) => from.current && setDraft(make(from.current, at(e), e.shiftKey))}
      onPointerUp={(e) => {
        const s = from.current && make(from.current, at(e), e.shiftKey)
        from.current = null
        setDraft(null)
        if (s) addShape(found, s)
      }}
      onPointerCancel={() => ((from.current = null), setDraft(null))}
    >
      {draft && <Outline W={W} H={H} on={carried(place, still(draft))} d={outlineOf(still(draft))} />}
      <Hint text={m.cut.drawHint} />
    </div>
  )
}

/** The pen: a click is a corner, a drag a curve; the first point, Enter or a double-click closes it. */
function DrawPen({ found }: { found: Found }) {
  const m = useT()
  const { ref, W, H, at, px, css, hold } = useFrame()
  const playhead = useStudio((s) => s.playhead)
  const place = placeOf(found.item, playhead)
  // On the item's picture, their handles as offsets.
  const [points, setPoints] = useState<ShapePoint[]>([])
  const [over, setOver] = useState<Pt | null>(null)
  const down = useRef<{ at: Pt; bent: boolean } | null>(null)
  const close = () => {
    if (points.length >= 3) addShape(found, newPen(points))
  }
  useDrawKeys(() => {
    down.current = null
    setPoints(points.slice(0, -1))
    return points.length > 0
  }, close)
  const shown = (q: Pt): string => {
    const p = onFrame(place, q)
    return `${p.x} ${p.y}`
  }
  const arm = (p: ShapePoint, k: 'in' | 'out'): Pt => ({ x: p.x + (p[k]?.x ?? 0), y: p.y + (p[k]?.y ?? 0) })
  const near = (p: Pt): boolean => {
    if (points.length < 3) return false
    const o = onFrame(place, points[0]!)
    return Math.hypot(o.x - p.x, o.y - p.y) <= CLOSE_PX * px()
  }
  const line = points.map((p, i) => (i === 0 ? `M${shown(p)}` : `C${shown(arm(points[i - 1]!, 'out'))} ${shown(arm(p, 'in'))} ${shown(p)}`)).join('')
  const next = points.length > 0 && over && !down.current ? `L${near(over) ? shown(points[0]!) : `${over.x} ${over.y}`}` : ''
  return (
    <div
      ref={ref}
      data-testid="cut-draw"
      className="cut-tools"
      onPointerDown={(e) => {
        if (e.button !== 0) return
        e.stopPropagation()
        const p = at(e)
        if (near(p)) return close()
        const q = onPicture(place, p)
        // A double-click's second press is no point of its own.
        const end = points.at(-1)
        const same = end && Math.hypot(onFrame(place, end).x - p.x, onFrame(place, end).y - p.y) < MOVED_PX * px()
        if (!q || same || points.length >= 200) return
        down.current = { at: p, bent: false }
        hold(e)
        setPoints([...points, q])
      }}
      onPointerMove={(e) => {
        const p = at(e)
        setOver(p)
        const d = down.current
        if (!d || (!d.bent && Math.hypot(p.x - d.at.x, p.y - d.at.y) < MOVED_PX * px())) return
        d.bent = true
        const q = onPicture(place, p)
        if (q) setPoints((ps) => ps.map((k, i) => (i === ps.length - 1 ? { ...k, out: { x: q.x - k.x, y: q.y - k.y }, in: { x: k.x - q.x, y: k.y - q.y } } : k)))
      }}
      onPointerUp={() => (down.current = null)}
      onDoubleClick={close}
    >
      <Outline W={W} H={H} d={line + next} />
      {points.map((p, i) => (
        <span key={i} className={i === 0 && points.length >= 3 ? 'cut-dot first' : 'cut-dot'} style={css(onFrame(place, p))} />
      ))}
      <Hint text={points.length < 3 ? m.cut.penHint : m.cut.penClose} />
    </div>
  )
}

/** A new shape as it lies: its numbers have no keys yet. */
const still = (s: Shape): ShapeAt => ({ id: s.id, kind: s.kind, x: Number(s.x), y: Number(s.y), w: Number(s.w), h: Number(s.h), rotation: 0, feather: 0, invert: false })

function outlineOf(s: ShapeAt): string {
  const [x, y] = [s.w / 2, s.h / 2]
  if (s.kind === 'pen') return penPath(s.points ?? [], s.w, s.h)
  if (s.kind === 'rect') return `M${-x} ${-y}H${x}V${y}H${-x}Z`
  return `M${-x} 0A${x} ${y} 0 1 1 ${x} 0A${x} ${y} 0 1 1 ${-x} 0Z`
}
/** The SVG transform that takes a shape's own box to the frame, its item's transform included. */
function carried(v: ReturnType<typeof placeOf>, s: ShapeAt): string {
  return `translate(${v.x + v.anchorX} ${v.y + v.anchorY}) scale(${v.scale * v.scaleX} ${v.scale * v.scaleY}) rotate(${v.rotation}) translate(${s.x - v.anchorX} ${s.y - v.anchorY}) rotate(${s.rotation})`
}
/** A line that shows on any picture: light over dark. */
export const Outline = ({ W, H, d, on }: { W: number; H: number; d: string; on?: string }) => (
  <svg className="cut-line" viewBox={`${-W / 2} ${-H / 2} ${W} ${H}`} preserveAspectRatio="none" aria-hidden="true">
    <path className="cut-under" d={d} transform={on} />
    <path className="cut-over" d={d} transform={on} />
  </svg>
)

type Grip = { on: 'move' } | { on: 'corner'; corner: Corner } | { on: 'turn' } | { on: 'point' | 'in' | 'out'; i: number }
type Drag = { grip: Grip; from: Pt; s: ShapeAt; moved: boolean }
type Held = { clientX: number; clientY: number; shiftKey: boolean; altKey: boolean }

const r5 = (n: number): number => Math.round(n * 1e5) / 1e5 + 0
const rounded = (p: Pt): Pt => ({ x: r5(p.x), y: r5(p.y) })

function Handles({ found, shape }: { found: Found; shape: Shape }) {
  const m = useT()
  const { ref, W, H, at, px, css, hold } = useFrame()
  const playhead = useStudio((s) => s.playhead)
  const held = useStudio(agentBusy)
  const draft = useCut((s) => (s.draft?.item === found.item.id ? s.draft.shapes : null))
  const drag = useRef<Drag | null>(null)
  const [point, setPoint] = useState<number | null>(null)
  const { item } = found
  const place = placeOf(item, playhead)
  const shapes = item.shapes ?? []
  const now = shapesNow(item, playhead)
  const s = (draft ?? now).find((x) => x.id === shape.id)
  const put = (next: Shape) => setShapes(found, shapes.map((x) => (x.id === shape.id ? next : x)))

  // Delete takes the chosen point, else the shape, before the timeline takes the key for the clip.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.key !== 'Delete' && e.key !== 'Backspace') || !useCut.getState().inHand || keyElsewhere(e, ', [data-panel]')) return
      e.preventDefault()
      e.stopPropagation()
      if (point === null) return setShapes(found, shapes.filter((x) => x.id !== shape.id))
      if (!shape.points || shape.points.length <= 3) return
      if (!held) setPoint(null)
      put({ ...shape, points: shape.points.filter((_, i) => i !== point) })
    }
    // A press anywhere but on a point lets it go, one off the shape lets that go: the key is the timeline's again.
    const onDown = (e: PointerEvent) => {
      const on = e.target instanceof Element ? e.target : null
      if (!on?.closest('.cut-dot, .cut-arm')) setPoint(null)
      useCut.setState({ inHand: !!on && on !== ref.current && !!ref.current?.contains(on) })
    }
    window.addEventListener('keydown', onKey, true)
    window.addEventListener('pointerdown', onDown, true)
    return () => {
      window.removeEventListener('keydown', onKey, true)
      window.removeEventListener('pointerdown', onDown, true)
    }
  })
  useEffect(() => () => useCut.setState({ draft: null }), [])
  if (!s) return null

  const dragged = (d: Drag, e: Held): ShapeAt | null => {
    const [a, b] = [onPicture(place, d.from), onPicture(place, at(e))]
    if (!a || !b) return null
    const g = d.grip
    if (g.on === 'move') {
      const by = { x: b.x - a.x, y: b.y - a.y }
      if (e.shiftKey) by[Math.abs(by.x) > Math.abs(by.y) ? 'y' : 'x'] = 0
      return { ...d.s, x: d.s.x + by.x, y: d.s.y + by.y }
    }
    if (g.on === 'corner') return { ...d.s, ...resized(d.s, g.corner, b, e.shiftKey) }
    if (g.on === 'turn') {
      const to = (Math.atan2(b.y - d.s.y, b.x - d.s.x) * 180) / Math.PI + 90
      // The nearest turn to where it was, so keys do not spin the long way round.
      const deg = d.s.rotation + ((((to - d.s.rotation + 180) % 360) + 360) % 360) - 180
      return { ...d.s, rotation: e.shiftKey ? Math.round(deg / 15) * 15 : deg }
    }
    const c = intoBox(d.s, b)
    const q = { x: c.x / (d.s.w || 1), y: c.y / (d.s.h || 1) }
    const points = d.s.points?.map((p, i): ShapePoint => {
      if (i !== g.i) return p
      if (g.on === 'point') return { ...p, ...q }
      const arm = { x: q.x - p.x, y: q.y - p.y }
      // The other side stays in line with it (Alt: this one alone).
      const other = e.altKey ? {} : { [g.on === 'in' ? 'out' : 'in']: { x: -arm.x, y: -arm.y } }
      return { ...p, ...other, [g.on]: arm }
    })
    return points ? { ...d.s, points } : null
  }
  const down = (e: ReactPointerEvent, grip: Grip) => {
    if (e.button !== 0 || held) return
    e.stopPropagation()
    if (grip.on === 'point') setPoint(grip.i)
    drag.current = { grip, from: at(e), s, moved: false }
    hold(e)
  }
  const move = (e: ReactPointerEvent) => {
    const d = drag.current
    if (!d) return
    const p = at(e)
    if (!d.moved && Math.hypot(p.x - d.from.x, p.y - d.from.y) < MOVED_PX * px()) return
    d.moved = true
    const next = dragged(d, e)
    if (next) useCut.setState({ draft: { item: item.id, shapes: now.map((x) => (x.id === s.id ? next : x)) } })
  }
  const up = (e: ReactPointerEvent) => {
    const d = drag.current
    drag.current = null
    const next = d?.moved ? dragged(d, e) : null
    if (d && next) {
      const to: Partial<Record<ShapeNumber, number>> = {}
      for (const k of ['x', 'y', 'w', 'h', 'rotation'] as const) if (next[k] !== d.s[k]) to[k] = next[k]
      const out = changed(shape, itemKeyFrame(item, playhead - item.start), to)
      if (next.points && next.points !== d.s.points) out.points = next.points.map((p) => ({ ...rounded(p), ...(p.in ? { in: rounded(p.in) } : {}), ...(p.out ? { out: rounded(p.out) } : {}) }))
      put(out)
    }
    useCut.setState({ draft: null })
  }
  /** A corner becomes a curve, a curve a corner. */
  const bend = (i: number) => {
    if (held || !shape.points) return
    const n = shape.points.length
    const p = shape.points[i]!
    const [a, b] = [shape.points[(i + n - 1) % n]!, shape.points[(i + 1) % n]!]
    const arm = rounded({ x: (b.x - a.x) / 6, y: (b.y - a.y) / 6 })
    const next: ShapePoint = p.in || p.out ? { x: p.x, y: p.y } : { x: p.x, y: p.y, in: { x: -arm.x, y: -arm.y }, out: arm }
    put({ ...shape, points: shape.points.map((q, k) => (k === i ? next : q)) })
  }

  const spot = (b: Pt) => css(onFrame(place, fromBox(s, b)))
  const top = onFrame(place, fromBox(s, { x: 0, y: -s.h / 2 }))
  const mid = onFrame(place, s)
  const away = Math.hypot(top.x - mid.x, top.y - mid.y) || 1
  const knob = { x: top.x + ((top.x - mid.x) / away) * KNOB_PX * px(), y: top.y + ((top.y - mid.y) / away) * KNOB_PX * px() }
  const on = carried(place, s)
  const chosen = point === null ? undefined : s.points?.[point]
  return (
    <div ref={ref} data-testid="cut-shape" className="cut-tools cut-handles" onPointerMove={move} onPointerUp={up} onPointerCancel={() => ((drag.current = null), useCut.setState({ draft: null }))}>
      <Outline W={W} H={H} d={outlineOf(s)} on={on} />
      <svg className="cut-line cut-grab" viewBox={`${-W / 2} ${-H / 2} ${W} ${H}`} preserveAspectRatio="none">
        <path data-testid="cut-body" role="img" aria-label={shapeName(shapes, shape.id, m)} transform={on} d={outlineOf(s)} onPointerDown={(e) => down(e, { on: 'move' })} />
      </svg>
      {CORNERS.map((c) => (
        <span key={c} data-testid={`cut-${c}`} className="cut-corner" style={spot({ x: (c.endsWith('e') ? 0.5 : -0.5) * s.w, y: (c.startsWith('s') ? 0.5 : -0.5) * s.h })} onPointerDown={(e) => down(e, { on: 'corner', corner: c })} />
      ))}
      <span data-testid="cut-turn" className="cut-turn" title={m.properties.rotation} style={css(knob)} onPointerDown={(e) => down(e, { on: 'turn' })} />
      {s.points?.map((p, i) => (
        <span key={i} data-testid={`cut-point-${i}`} className={i === point ? 'cut-dot grab on' : 'cut-dot grab'} title={m.cut.pointHint} style={spot({ x: p.x * s.w, y: p.y * s.h })} onPointerDown={(e) => down(e, { on: 'point', i })} onDoubleClick={() => bend(i)} />
      ))}
      {chosen &&
        (['in', 'out'] as const).map((k) => {
          const arm = chosen[k]
          return arm && <span key={k} data-testid={`cut-arm-${k}`} className="cut-arm" style={spot({ x: (chosen.x + arm.x) * s.w, y: (chosen.y + arm.y) * s.h })} onPointerDown={(e) => down(e, { on: k, i: point! })} />
        })}
    </div>
  )
}
