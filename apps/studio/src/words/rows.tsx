// The rows of the inspector's parts for captions and texts: a label, then its control.
import { useEffect, useId, useRef, useState, type ReactNode } from 'react'
import { useDropWhenHeld } from '../ui/half'
import { fonts } from './fonts'

export const Row = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="words-look-row">
    <span className="prop-label">{label}</span>
    {children}
  </div>
)

export function Choice<T extends string>({ label, value, options, held, onChange }: { label: string; value: T; options: readonly { id: T; name: string }[]; held: boolean; onChange(v: T): void }) {
  const group = useId()
  return (
    <div role="radiogroup" aria-label={label} className="gen-pills">
      {options.map((o) => (
        <label key={o.id} className={value === o.id ? 'gen-pill on' : 'gen-pill'}>
          <input type="radio" name={group} checked={value === o.id} disabled={held} onChange={() => onChange(o.id)} />
          {o.name}
        </label>
      ))}
    </div>
  )
}

export function FontRow({ label, value, held, onChange }: { label: string; value: string; held: boolean; onChange(v: string): void }) {
  return (
    <Row label={label}>
      <select className="prop-select" aria-label={label} value={value} disabled={held} onChange={(e) => onChange(e.target.value)}>
        {[...new Set([value, ...fonts()])].map((f) => (
          <option key={f}>{f}</option>
        ))}
      </select>
    </Row>
  )
}

type NumberRowProps = {
  label: string
  value: number
  min: number
  max: number
  step?: number
  unit?: string | undefined
  held: boolean
  fit?(v: number): boolean
  /** While the slider is dragged. */
  onLive?(v: number): void
  onChange(v: number): void
}

/** A slider and its number. Both send once, when they are let go or left: one drag is one undo. */
export function NumberRow({ label, value, min, max, step = 1, unit, held, fit, onLive, onChange }: NumberRowProps) {
  const slider = useRef<HTMLInputElement>(null)
  const [drag, setDrag] = useState<number | null>(null)
  const [typed, setTyped] = useState<string | null>(null)
  const send = useRef<(v: number) => void>(() => {})
  send.current = (v) => {
    const n = Math.min(max, Math.max(min, Number((Math.round(v / step) * step).toFixed(4))))
    if (n !== value && (!fit || fit(n))) onChange(n)
  }
  useEffect(() => {
    const el = slider.current
    const done = () => {
      setDrag(null)
      send.current(Number(el!.value))
    }
    el?.addEventListener('change', done)
    return () => el?.removeEventListener('change', done)
  }, [])
  useDropWhenHeld(
    held,
    () => drag !== null || typed !== null,
    () => {
      setDrag(null)
      setTyped(null)
    },
  )
  const live = (v: number) => {
    setDrag(v)
    onLive?.(v)
  }
  const leave = () => {
    if (typed !== null && typed.trim() !== '' && Number.isFinite(Number(typed))) send.current(Number(typed))
    setTyped(null)
  }
  return (
    <div className="words-look-row num">
      <span className="prop-label">{label}</span>
      <input ref={slider} type="range" aria-label={label} min={min} max={max} step={step} value={drag ?? value} disabled={held} onChange={(e) => e.nativeEvent.type === 'input' && live(Number(e.target.value))} />
      <span className="prop-number">
        <input
          type="number"
          aria-label={label}
          min={min}
          max={max}
          step={step}
          value={typed ?? drag ?? value}
          disabled={held}
          onChange={(e) => setTyped(e.target.value)}
          onBlur={leave}
          onKeyDown={(e) => {
            if (e.key === 'Enter') leave()
            else if (e.key === 'Escape' && typed !== null) {
              e.stopPropagation()
              setTyped(null)
            }
          }}
        />
        <span className="prop-unit">{unit ?? ''}</span>
      </span>
    </div>
  )
}
