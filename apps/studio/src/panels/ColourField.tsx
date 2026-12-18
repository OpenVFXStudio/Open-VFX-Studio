// A colour well for the Effects list (a flash's colour, a page effect's colour settings).
import { useEffect, useRef, useState } from 'react'

/** A colour well that sends its colour once it is chosen (the picker's `change`), not on every move inside it. */
export function ColourField({ label, value, disabled, onCommit }: { label: string; value: string; disabled: boolean; onCommit(c: string): void }) {
  const ref = useRef<HTMLInputElement>(null)
  const [draft, setDraft] = useState<string | null>(null)
  const commit = useRef(onCommit)
  commit.current = onCommit
  useEffect(() => {
    const el = ref.current
    if (!el) return
    const done = () => {
      setDraft(null)
      commit.current(el.value.toLowerCase())
    }
    el.addEventListener('change', done)
    return () => el.removeEventListener('change', done)
  }, [])
  useEffect(() => {
    if (disabled) setDraft(null)
  }, [disabled])
  return (
    <input
      ref={ref}
      type="color"
      className="fx-colour"
      aria-label={label}
      value={draft ?? value}
      disabled={disabled}
      // Moves inside the picker only show; the change event above sends.
      onChange={(e) => e.nativeEvent.type === 'input' && setDraft(e.target.value)}
      onBlur={() => setDraft(null)}
    />
  )
}
