// A plain field for a number. Not `type="number"`: that one takes the comma or the point of the browser's own language only,
// whatever the studio speaks. This one takes both (typedNumber) and shows the point, as every other field does.
import { useState } from 'react'
import { typedNumber } from '../i18n/format'
import { useDropWhenHeld } from './half'

type Props = {
  label: string
  /** null: empty. */
  value: number | null
  min?: number | undefined
  max?: number | undefined
  /** What the arrow keys change it by. */
  step?: number
  disabled?: boolean
  className?: string
  /** Each number as it is typed, null while there is none; with `late` only on Enter or when the field is left. */
  onChange(v: number | null): void
  /** Several with different values: a dash stands in it until something is typed. */
  mixed?: boolean
  late?: boolean
}

const read = (text: string): number | null => {
  const v = typedNumber(text)
  return Number.isFinite(v) ? v : null
}

export function NumberField({ label, value, min, max, step = 1, disabled, className, onChange, late, mixed }: Props) {
  const [text, setText] = useState<string | null>(null)
  useDropWhenHeld(
    disabled === true,
    () => late === true && text !== null,
    () => setText(null),
  )
  // What is typed stays as it is written ("0,50") for as long as it is what the value says.
  const shown = text !== null && (late || read(text) === value) ? text : value === null || mixed ? '' : String(value)
  const put = (typed: string) => {
    setText(typed)
    if (!late) onChange(read(typed))
  }
  const leave = () => {
    const v = text === null ? null : read(text)
    setText(null)
    if (late && v !== null) onChange(v)
  }
  const nudge = (by: number) => {
    const from = read(shown) ?? value ?? min ?? 0
    const to = Number((from + by * step).toFixed(6))
    put(String(Math.min(max ?? to, Math.max(min ?? to, to))))
  }
  return (
    <input
      type="text"
      inputMode="decimal"
      role="spinbutton"
      aria-label={label}
      aria-valuenow={value ?? undefined}
      aria-valuemin={min}
      aria-valuemax={max}
      autoComplete="off"
      className={className}
      value={shown}
      placeholder={mixed ? '–' : undefined}
      disabled={disabled}
      onChange={(e) => put(e.target.value)}
      onBlur={leave}
      onKeyDown={(e) => {
        if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
          e.preventDefault()
          nudge(e.key === 'ArrowUp' ? 1 : -1)
        } else if (!late) return
        else if (e.key === 'Enter') leave()
        else if (e.key === 'Escape' && text !== null) {
          e.stopPropagation()
          setText(null)
        }
      }}
    />
  )
}
