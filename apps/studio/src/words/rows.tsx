// The rows of the inspector's parts for captions and texts: a label, then its control.
import { useEffect, useId, useRef, useState, type ReactNode } from 'react'
import { useDropWhenHeld } from '../ui/half'
import { NumberField } from '../ui/NumberField'
import { fonts } from './fonts'

export const Row = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="words-look-row">
    <span className="prop-label" title={label}>{label}</span>
    {children}
  </div>
)

/** A few options as joined segments (DESIGN.md §0). `why`: the id of the line that says why it cannot be changed. */
export function Choice<T extends string | number>({ label, value, options, held, why, onChange }: { label: string; value: T; options: readonly { id: T; name: string }[]; held: boolean; why?: string; onChange(v: T): void }) {
  const group = useId()
  return (
    <div role="radiogroup" aria-label={label} aria-describedby={why} className="gen-pills">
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
      <select className="prop-select" aria-label={label} value={value} disabled={held} style={{ fontFamily: `"${value}", sans-serif` }} onChange={(e) => onChange(e.target.value)}>
        {[...new Set([value, ...fonts()])].map((f) => (
          <option key={f} style={{ fontFamily: `"${f}"` }}>
            {f}
          </option>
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
    () => drag !== null,
    () => setDrag(null),
  )
  const live = (v: number) => {
    setDrag(v)
    onLive?.(v)
  }
  return (
    <div className="words-look-row num">
      <span className="prop-label" title={label}>{label}</span>
      <input ref={slider} type="range" aria-label={label} min={min} max={max} step={step} value={drag ?? value} disabled={held} onChange={(e) => e.nativeEvent.type === 'input' && live(Number(e.target.value))} />
      <span className="prop-number">
        <NumberField label={label} min={min} max={max} step={step} value={drag ?? value} disabled={held} late onChange={(v) => v !== null && send.current(v)} />
        <span className="prop-unit">{unit ?? ''}</span>
      </span>
    </div>
  )
}
