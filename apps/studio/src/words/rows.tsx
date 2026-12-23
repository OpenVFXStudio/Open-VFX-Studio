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

/** A few options as joined segments (DESIGN.md §0); `off`: one that cannot be chosen now. `why`: the id of the line that says why it cannot be changed. */
export function Choice<T extends string | number>({ label, value, options, held, why, onChange }: { label: string; value: T; options: readonly { id: T; name: string; off?: boolean }[]; held: boolean; why?: string; onChange(v: T): void }) {
  const group = useId()
  return (
    <div role="radiogroup" aria-label={label} aria-describedby={why} className="gen-pills">
      {options.map((o) => (
        <label key={o.id} className={value === o.id ? 'gen-pill on' : 'gen-pill'}>
          <input type="radio" name={group} checked={value === o.id} disabled={held || o.off === true} onChange={() => onChange(o.id)} />
          {o.name}
        </label>
      ))}
    </div>
  )
}

export function FontRow({ label, value, mixed = false, held, onChange }: { label: string; value: string; mixed?: boolean; held: boolean; onChange(v: string): void }) {
  return (
    <Row label={label}>
      <select className="prop-select" aria-label={label} value={mixed ? '' : value} disabled={held} style={mixed ? undefined : { fontFamily: `"${value}", sans-serif` }} onChange={(e) => e.target.value && onChange(e.target.value)}>
        {mixed && <option value="">–</option>}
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
  /** Several with different values. */
  mixed?: boolean
  /** `by`: how far it was dragged; absent when typed. */
  onChange(v: number, by?: number): void
}

/** A slider and its number. Both send once, when they are let go or left: one drag is one undo. */
export function NumberRow({ label, value, min, max, step = 1, unit, held, fit, onLive, mixed = false, onChange }: NumberRowProps) {
  const slider = useRef<HTMLInputElement>(null)
  const [drag, setDrag] = useState<number | null>(null)
  const send = useRef<(v: number, dragged?: boolean) => void>(() => {})
  send.current = (v, dragged = false) => {
    const n = Math.min(max, Math.max(min, Number((Math.round(v / step) * step).toFixed(4))))
    if ((n !== value || (mixed && !dragged)) && (!fit || fit(n))) onChange(n, dragged ? n - value : undefined)
  }
  useEffect(() => {
    const el = slider.current
    const done = () => {
      setDrag(null)
      send.current(Number(el!.value), true)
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
        <NumberField label={label} min={min} max={max} step={step} value={drag ?? value} mixed={mixed && drag === null} disabled={held} late onChange={(v) => v !== null && send.current(v)} />
        <span className="prop-unit">{unit ?? ''}</span>
      </span>
    </div>
  )
}
