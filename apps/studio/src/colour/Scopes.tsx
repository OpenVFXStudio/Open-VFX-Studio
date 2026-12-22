// The scopes of the picture the preview shows (pro editor, stage 4): waveform, parade, vectorscope, histogram. They read
// the preview only while they are on screen.
import { useEffect, useRef, useState } from 'react'
import { useT } from '../i18n'
import { readKept, writeKept } from '../kept'
import { drawScope, SCOPE_H, SCOPE_W, SCOPES, vectorPoint, type Pixels, type Scope } from './scope'
import { watchStage } from './stagePicture'
import '../styles/colour.css'

const KEPT = 'ovs.colour.scope'
/** 75% colour bars, the vectorscope's marks. */
const BARS = [
  ['R', 191, 0, 0],
  ['Y', 191, 191, 0],
  ['G', 0, 191, 0],
  ['C', 0, 191, 191],
  ['B', 0, 0, 191],
  ['M', 191, 0, 191],
] as const

export function Scopes() {
  const m = useT()
  const [kind, setKind] = useState<Scope>(() => SCOPES.find((s) => s === readKept(KEPT)) ?? 'waveform')
  const box = useRef<HTMLDivElement>(null)
  const canvas = useRef<HTMLCanvasElement>(null)
  const last = useRef<Pixels | null>(null)
  const drawn = useRef(kind)
  drawn.current = kind
  const draw = () => {
    const g = last.current && canvas.current?.getContext('2d')
    if (g && last.current) g.putImageData(new ImageData(drawScope(drawn.current, last.current), SCOPE_W, SCOPE_H), 0, 0)
  }
  useEffect(draw, [kind])
  useEffect(() => {
    let stop: (() => void) | null = null
    const show = (on: boolean) => {
      if (on && !stop)
        stop = watchStage((p) => {
          last.current = p
          draw()
        })
      else if (!on && stop) {
        stop()
        stop = null
      }
    }
    if (typeof IntersectionObserver === 'undefined') show(true)
    const seen = typeof IntersectionObserver === 'undefined' ? null : new IntersectionObserver((e) => show(e.at(-1)!.isIntersecting))
    if (box.current) seen?.observe(box.current)
    return () => {
      seen?.disconnect()
      show(false)
    }
  }, [])
  return (
    <div ref={box} className="colour-scopes">
      <div role="radiogroup" aria-label={m.colour.scopes} className="colour-tabs wide">
        {SCOPES.map((s) => (
          <label key={s} className={kind === s ? 'on' : ''} title={m.colour.scopeWhat[s]}>
            <input
              type="radio"
              name="colour-scope"
              checked={kind === s}
              onChange={() => {
                setKind(s)
                writeKept(KEPT, s)
              }}
            />
            <span>{m.colour.scope[s]}</span>
          </label>
        ))}
      </div>
      <div className="colour-scope" data-scope={kind}>
        <Marks kind={kind} />
        <canvas ref={canvas} width={SCOPE_W} height={SCOPE_H} role="img" aria-label={m.colour.scopeOf(m.colour.scope[kind])} />
      </div>
    </div>
  )
}

/** The lines and marks a trace is read against. */
function Marks({ kind }: { kind: Scope }) {
  const w = SCOPE_W
  const h = SCOPE_H
  if (kind === 'vectorscope')
    return (
      <svg viewBox={`0 0 ${w} ${h}`} aria-hidden="true">
        <path d={`M${w / 2} 4V${h - 4}M${w / 2 - h / 2 + 4} ${h / 2}H${w / 2 + h / 2 - 4}`} />
        <circle cx={w / 2} cy={h / 2} r={h / 2 - 4} />
        {/* Where skin lies, whatever its shade. */}
        <path className="skin" d={`M${w / 2} ${h / 2}l${Math.cos((123 * Math.PI) / 180) * (h / 2 - 4)} ${-Math.sin((123 * Math.PI) / 180) * (h / 2 - 4)}`} />
        {BARS.map(([name, r, g, b]) => {
          const p = vectorPoint(r, g, b)
          return (
            <g key={name}>
              <rect x={p.x - 5} y={p.y - 5} width={10} height={10} />
              <text x={p.x + (p.x < w / 2 ? -9 : 9)} y={p.y + 4} textAnchor={p.x < w / 2 ? 'end' : 'start'}>
                {name}
              </text>
            </g>
          )
        })}
      </svg>
    )
  if (kind === 'histogram')
    return (
      <svg viewBox={`0 0 ${w} ${h}`} aria-hidden="true">
        <path d={[1, 2, 3].map((n) => `M${(w * n) / 4} 0V${h}`).join('')} />
      </svg>
    )
  return (
    <svg viewBox={`0 0 ${w} ${h}`} aria-hidden="true">
      <path d={[1, 2, 3].map((n) => `M0 ${(h * n) / 4}H${w}`).join('')} />
      {[75, 50, 25].map((n) => (
        <text key={n} x={3} y={h - (h * n) / 100 - 3}>
          {n}
        </text>
      ))}
    </svg>
  )
}
