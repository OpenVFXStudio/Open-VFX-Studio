// The curves of a clip (pro editor, stage 4): one for every channel together and one for each. A press on the empty graph
// makes a point and takes hold of it; Delete, a double-click, or a pull well off the graph takes one away. The curve drawn is
// the one the render works out (grade.ts curveLevel).
import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'
import { CHANNELS, CURVE_POINTS_MAX, curveLevel, type CurveKey, type CurvePoint } from '@ovs/project/grade'
import { useT } from '../i18n'
import { anyHas, useColourClip } from './clip'
import { addPoint, movePoint, STRAIGHT, storedCurve } from './edit'
import { endDraft, showDraft } from './live'
import { ResetButton } from './ResetButton'
import '../styles/colour.css'

/** The graph in its own units. */
const W = 170
const H = 100
/** Longer than the system's double click, from its first press. */
const DOUBLE_MS = 700
const KEYS = ['curve', 'curveR', 'curveG', 'curveB'] as const satisfies readonly CurveKey[]
const channelOf = (k: CurveKey): 'All' | (typeof CHANNELS)[number] => (k === 'curve' ? 'All' : (k.slice(-1) as (typeof CHANNELS)[number]))

function lineOf(p: readonly CurvePoint[]): string {
  let d = ''
  for (let i = 0; i <= W; i++) d += `${i ? 'L' : 'M'}${i} ${(H - curveLevel(p, i / W) * H).toFixed(2)}`
  return d
}

export function ColourCurves() {
  const m = useT()
  const c = useColourClip()
  const [which, setWhich] = useState<CurveKey>('curve')
  const [at, setAt] = useState<number | null>(null)
  const [draft, setDraftState] = useState<CurvePoint[] | null>(null)
  const drawn = useRef<CurvePoint[] | null>(null)
  const held = useRef<number | null>(null)
  const svg = useRef<SVGSVGElement>(null)
  /** When a press last made a point. */
  const madeAt = useRef(-Infinity)
  const id = c?.item.id
  const drop = () => {
    held.current = null
    if (!drawn.current) return
    drawn.current = null
    setDraftState(null)
    endDraft()
  }
  useEffect(() => {
    setAt(null)
    return drop
  }, [id, which])
  const locked = !c || c.held
  useEffect(() => {
    if (locked) drop()
  }, [locked])
  if (!c) return null
  const color = c.item.color
  const points = draft ?? color?.[which] ?? STRAIGHT
  const name = m.colour.curveOf[channelOf(which)]

  const show = (p: CurvePoint[]) => {
    drawn.current = p
    setDraftState(p)
    showDraft(c.item.id, { [which]: p })
  }
  const save = (p: CurvePoint[], key?: string) => {
    const next = storedCurve(p)
    if (JSON.stringify(next ?? undefined) !== JSON.stringify(color?.[which])) c.send({ [which]: next }, {}, key)
    drop()
  }
  const place = (e: PointerEvent) => {
    const r = svg.current!.getBoundingClientRect()
    return { x: (e.clientX - r.left) / Math.max(1, r.width), y: 1 - (e.clientY - r.top) / Math.max(1, r.height) }
  }
  const down = (e: PointerEvent<SVGSVGElement>) => {
    if (locked || e.button !== 0) return
    const on = (e.target as Element).closest('[data-point]')
    let i = on ? Number(on.getAttribute('data-point')) : -1
    if (i < 0) {
      if (points.length >= CURVE_POINTS_MAX) return
      const { x, y } = place(e)
      const made = addPoint(points, x, y)
      if (!made) return
      show(made.points)
      madeAt.current = e.timeStamp
      i = made.at
    }
    held.current = i
    setAt(i)
    svg.current?.setPointerCapture?.(e.pointerId)
  }
  const drag = (e: PointerEvent<SVGSVGElement>) => {
    if (held.current === null) return
    const { x, y } = place(e)
    show(movePoint(drawn.current ?? points, held.current, x, y))
  }
  const up = (e: PointerEvent<SVGSVGElement>) => {
    const i = held.current
    if (i === null) return
    held.current = null
    const { x, y } = place(e)
    const p = drawn.current
    if (!p) return
    if (p.length > 2 && (x < -0.15 || x > 1.15 || y < -0.3 || y > 1.3)) {
      setAt(null)
      save(p.filter((_, n) => n !== i))
    } else save(p)
  }
  const remove = (i: number) => {
    if (locked || points.length <= 2) return
    setAt(Math.max(0, i - 1))
    save(points.filter((_, n) => n !== i))
  }
  const arrows = (e: KeyboardEvent, i: number) => {
    const by = e.shiftKey ? 0.1 : 0.01
    const d = { ArrowLeft: [-by, 0], ArrowRight: [by, 0], ArrowUp: [0, by], ArrowDown: [0, -by] }[e.key]
    if (d) {
      if (!locked) save(movePoint(points, i, points[i]![0] + d[0]!, points[i]![1] + d[1]!), `${which} ${i}`)
    } else if (e.key === 'Delete' || e.key === 'Backspace') remove(i)
    else return
    e.preventDefault()
    e.stopPropagation()
  }
  // From the keyboard: a point in the middle of the widest gap.
  const add = () => {
    let i = 0
    for (let n = 0; n + 1 < points.length; n++) if (points[n + 1]![0] - points[n]![0] > points[i + 1]![0] - points[i]![0]) i = n
    const x = (points[i]![0] + points[i + 1]![0]) / 2
    const made = addPoint(points, x, curveLevel(points, x))
    if (!made) return
    setAt(made.at)
    save(made.points)
  }
  const pick = at !== null ? points[at] : undefined
  const pct = (v: number) => `${Math.round(v * 100)}%`
  return (
    <div className="colour-curves">
      <div className="colour-head">
        <div role="radiogroup" aria-label={m.colour.curves} className="colour-tabs">
          {KEYS.map((k) => (
            <label key={k} className={`${which === k ? 'on ' : ''}ch-${channelOf(k)}`} title={m.colour.curveOf[channelOf(k)]}>
              <input type="radio" name="colour-curve" checked={which === k} aria-label={m.colour.curveOf[channelOf(k)]} onChange={() => setWhich(k)} />
              <span aria-hidden="true">{k === 'curve' ? m.colour.all : channelOf(k)}</span>
              {color?.[k] !== undefined && <i className="colour-dot" />}
            </label>
          ))}
        </div>
        <span className="colour-readout" data-testid="curve-readout">
          {pick ? `${pct(pick[0])} → ${pct(pick[1])}` : ''}
        </span>
        <button type="button" className="colour-icon" aria-label={m.colour.addPoint} title={m.colour.addPoint} disabled={locked || points.length >= CURVE_POINTS_MAX} onClick={add}>
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <path d="M8 3.5v9M3.5 8h9" />
          </svg>
        </button>
        <ResetButton label={m.colour.resetOne(name)} disabled={locked || !anyHas(c, [which])} onClick={() => c.send({ [which]: null }, { how: 'clear' })} />
      </div>
      <svg ref={svg} className={`colour-graph ch-${channelOf(which)}${locked ? ' off' : ''}`} viewBox={`0 0 ${W} ${H}`} role="group" aria-label={name} data-testid="curve-graph" onPointerDown={down} onPointerMove={drag} onPointerUp={up} onPointerCancel={drop}>
        <path className="colour-grid" d={[1, 2, 3].map((n) => `M${(W * n) / 4} 0V${H}M0 ${(H * n) / 4}H${W}`).join('')} />
        <path className="colour-straight" d={`M0 ${H}L${W} 0`} />
        {which === 'curve' && CHANNELS.map((ch) => (color?.[`curve${ch}`] ? <path key={ch} className={`colour-line faint ch-${ch}`} d={lineOf(color[`curve${ch}`]!)} /> : null))}
        <path className="colour-line" d={lineOf(points)} />
        {points.map((p, i) => (
          <g
            key={i}
            data-point={i}
            role="slider"
            tabIndex={locked ? -1 : 0}
            aria-label={m.colour.point(i + 1, points.length)}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(p[1] * 100)}
            aria-valuetext={m.colour.pointAt(pct(p[0]), pct(p[1]))}
            className={at === i ? 'colour-point on' : 'colour-point'}
            onFocus={() => setAt(i)}
            onKeyDown={(e) => arrows(e, i)}
            // The second press of a double click on the empty graph is on the point the first one made: that one stays.
            onDoubleClick={(e) => e.timeStamp - madeAt.current > DOUBLE_MS && remove(i)}
          >
            <circle className="colour-hit" cx={p[0] * W} cy={H - p[1] * H} r={6} />
            <circle className="colour-mark" cx={p[0] * W} cy={H - p[1] * H} r={2.2} />
          </g>
        ))}
      </svg>
    </div>
  )
}
