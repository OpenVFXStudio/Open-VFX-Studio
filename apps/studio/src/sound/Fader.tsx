// A fader, a pan slider and a number field for them. While one is dragged the preview plays it (live.ts); letting go is
// one edit. The keys: arrows a small step, Page Up and Down a big one; a double click goes back to 0.
import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import { typedNumber } from '../i18n/format'
import { clampDb, faderDb, faderPart, tenth } from './faders'

type SlideProps = {
  label: string
  value: number
  held: boolean
  /** While it moves; undefined: it was let go or given up. */
  onDrag(v: number | undefined): void
  onDone(v: number): void
  text(v: number): string
}

/** What a slider does whatever its shape: a value of its own while it moves, one edit when it is let go. */
function useSlide({ value, held, onDrag, onDone }: SlideProps) {
  const [draft, setDraftState] = useState<number | null>(null)
  const at = useRef<number | null>(null)
  const pressed = useRef(false)
  const live = useRef({ value, held, onDrag, onDone })
  live.current = { value, held, onDrag, onDone }
  const move = (v: number) => {
    if (live.current.held) return
    at.current = v
    setDraftState(v)
    live.current.onDrag(v)
  }
  const end = (keep: boolean) => {
    const v = at.current
    pressed.current = false
    if (v === null) return
    at.current = null
    setDraftState(null)
    // The edit first: the preview never falls back to the old level between the two.
    if (keep && v !== live.current.value && !live.current.held) live.current.onDone(v)
    live.current.onDrag(undefined)
  }
  const endRef = useRef(end)
  endRef.current = end
  // An agent that starts to edit, or the strip going away, drops the half-made change.
  useEffect(() => {
    if (held) endRef.current(false)
  }, [held])
  useEffect(() => () => endRef.current(false), [])
  return {
    shown: draft ?? value,
    move,
    end,
    keys: (step: number, big: number, clamp: (v: number) => number) => (e: KeyboardEvent) => {
      const by = { ArrowUp: step, ArrowRight: step, ArrowDown: -step, ArrowLeft: -step, PageUp: big, PageDown: -big }[e.key]
      if (e.key === 'Escape' && at.current !== null) {
        e.stopPropagation()
        return end(false)
      }
      if (by === undefined || e.ctrlKey || e.metaKey || e.altKey) return
      e.preventDefault()
      e.stopPropagation()
      move(clamp((at.current ?? value) + by))
    },
    handlers: {
      onPointerDown: () => void (pressed.current = true),
      onPointerUp: () => end(true),
      onPointerCancel: () => end(false),
      onKeyUp: () => !pressed.current && end(true),
      onBlur: () => end(true),
    },
  }
}

/** A level, up and down. */
export function Fader(p: SlideProps) {
  const s = useSlide(p)
  return (
    <input
      type="range"
      className="snd-fader"
      min={0}
      max={1000}
      step={1}
      value={Math.round(faderPart(s.shown) * 1000)}
      aria-label={p.label}
      aria-orientation="vertical"
      aria-valuetext={p.text(s.shown)}
      disabled={p.held}
      onChange={(e) => s.move(faderDb(Number(e.target.value) / 1000))}
      onDoubleClick={() => !p.held && p.value !== 0 && p.onDone(0)}
      onKeyDown={s.keys(0.5, 3, clampDb)}
      {...s.handlers}
    />
  )
}

/** Left to right, -100 to 100; `value` is stored as -1 to 1. */
export function PanSlider(p: SlideProps) {
  const s = useSlide(p)
  const clamp = (v: number) => Math.min(1, Math.max(-1, Math.round(v * 100) / 100 + 0))
  return (
    <input
      type="range"
      className="snd-pan"
      min={-100}
      max={100}
      step={1}
      value={Math.round(s.shown * 100)}
      aria-label={p.label}
      aria-valuetext={p.text(s.shown)}
      title={`${p.label}: ${p.text(s.shown)}`}
      disabled={p.held}
      onChange={(e) => {
        const v = Number(e.target.value)
        s.move(Math.abs(v) < 4 ? 0 : clamp(v / 100))
      }}
      onDoubleClick={() => !p.held && p.value !== 0 && p.onDone(0)}
      onKeyDown={s.keys(0.05, 0.25, clamp)}
      {...s.handlers}
    />
  )
}

/** The level in numbers: typed in, Enter or leaving it keeps it, Escape gives it up. */
export function DbField({ label, value, held, onDone }: { label: string; value: number; held: boolean; onDone(v: number): void }) {
  const [text, setText] = useState<string | null>(null)
  const typed = useRef<string | null>(null)
  const put = (t: string | null) => {
    typed.current = t
    setText(t)
  }
  const done = () => {
    const t = typed.current
    put(null)
    if (t === null || held) return
    const v = typedNumber(t)
    if (Number.isFinite(v) && clampDb(v) !== tenth(value)) onDone(clampDb(v))
  }
  return (
    <input
      type="text"
      inputMode="decimal"
      className="snd-db"
      aria-label={label}
      value={text ?? tenth(value).toFixed(1)}
      disabled={held}
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => put(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === 'Enter') done()
        else if (e.key === 'Escape' && typed.current !== null) {
          put(null)
          e.stopPropagation()
        }
      }}
      onBlur={done}
    />
  )
}
