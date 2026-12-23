// The line between two panels of the editor: drag it, the arrow keys on it, or a double click for the first size. The
// size is the panel's own, kept when the drag ends; while dragging nothing is written.
import { useRef, useState } from 'react'

export interface SplitterProps {
  /** What it resizes, for screen readers: "Resize the library". */
  label: string
  /** The panel's id. */
  controls: string
  testId: string
  /** The panel is on this side of the line: dragging away from it makes it bigger. */
  panel: 'left' | 'right' | 'below'
  size: number
  range: { first: number; min: number; max: number }
  /** One arrow key's step. */
  step: number
  /** How much of `size` one pixel is (1; a share of a height: 1 / that height). */
  perPx?(): number
  /** `done`: the drag ended, or a key: keep it. */
  onSize(size: number, done: boolean): void
}

export function Splitter({ label, controls, testId, panel, size, range, step, perPx = () => 1, onSize }: SplitterProps) {
  const drag = useRef<{ at: number; from: number; to: number } | null>(null)
  const [dragging, setDragging] = useState(false)
  // What had the keys before the press: after a drag it has them again, so J K L, Escape and the arrows go on there.
  const before = useRef<Element | null>(null)
  const flat = panel === 'below'
  const clamp = (v: number) => Math.min(range.max, Math.max(range.min, v))
  const pos = (e: { clientX: number; clientY: number }) => (flat ? e.clientY : e.clientX)
  const sign = panel === 'left' ? 1 : -1
  const end = () => {
    const d = drag.current
    drag.current = null
    setDragging(false)
    if (d) onSize(d.to, true)
    if (d && d.to !== d.from && before.current instanceof HTMLElement && before.current.isConnected) before.current.focus({ preventScroll: true })
    before.current = null
  }
  const shown = (v: number) => (range.max <= 1 ? Math.round(v * 100) : Math.round(v))
  return (
    <div
      role="separator"
      className={`split split-${panel}${dragging ? ' dragging' : ''}`}
      data-testid={testId}
      aria-orientation={flat ? 'horizontal' : 'vertical'}
      aria-label={label}
      aria-controls={controls}
      aria-valuemin={shown(range.min)}
      aria-valuemax={shown(range.max)}
      aria-valuenow={shown(size)}
      tabIndex={0}
      // Else the browser looks for something to drag where the press was, once the line has moved away: a media tile.
      onMouseDown={(e) => {
        e.preventDefault()
        const had = document.activeElement
        if (had !== e.currentTarget && had !== document.body) before.current = had
        e.currentTarget.focus()
      }}
      onPointerDown={(e) => {
        if (e.button !== 0) return
        drag.current = { at: pos(e), from: size, to: size }
        e.currentTarget.setPointerCapture?.(e.pointerId)
        setDragging(true)
      }}
      onPointerMove={(e) => {
        const d = drag.current
        if (!d) return
        d.to = clamp(d.from + sign * (pos(e) - d.at) * perPx())
        onSize(d.to, false)
      }}
      onPointerUp={end}
      onPointerCancel={end}
      onKeyDown={(e) => {
        const by = { ArrowRight: flat ? 0 : sign, ArrowLeft: flat ? 0 : -sign, ArrowUp: flat ? 1 : 0, ArrowDown: flat ? -1 : 0 }[e.key]
        if (!by) return
        e.preventDefault()
        e.stopPropagation()
        onSize(clamp(size + by * step), true)
      }}
      onDoubleClick={() => onSize(range.first, true)}
    />
  )
}
