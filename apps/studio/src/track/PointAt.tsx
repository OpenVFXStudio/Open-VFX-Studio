// A layer over a picture on which something is pointed at: a box is dragged around it, or a click says "this". Escape puts
// it away.
import { useEffect, useRef, useState } from 'react'
import { takesEscape } from '../preview/toolEscape'
import type { FrameBox } from '../store'
import type { Place } from './follow'
import '../styles/cut.css'
import '../styles/track.css'

/** How far a drag goes before it is one, in pixels of the screen. */
const MOVED_PX = 3
type Pt = { x: number; y: number }
const within = (v: number) => Math.min(1, Math.max(0, v))
const boxOf = (a: Pt, b: Pt): FrameBox => ({ x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) })
const css = (b: FrameBox) => ({ left: `${b.x * 100}%`, top: `${b.y * 100}%`, width: `${b.w * 100}%`, height: `${b.h * 100}%` })

/** `onPlace` gets shares of the layer, 0 to 1. */
export function PointAt({ says, testId, onPlace, onEscape }: { says: string; testId: string; onPlace(at: Place): void; onEscape(): void }) {
  const ref = useRef<HTMLDivElement>(null)
  const from = useRef<{ at: Pt; x: number; y: number } | null>(null)
  const [box, setBox] = useState<FrameBox | null>(null)
  const away = useRef(onEscape)
  away.current = onEscape
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (takesEscape(e)) away.current()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [])
  const at = (e: { clientX: number; clientY: number }): Pt => {
    const b = ref.current!.getBoundingClientRect()
    return { x: within((e.clientX - b.left) / (b.width || 1)), y: within((e.clientY - b.top) / (b.height || 1)) }
  }
  const moved = (e: { clientX: number; clientY: number }) => !!from.current && Math.hypot(e.clientX - from.current.x, e.clientY - from.current.y) >= MOVED_PX
  return (
    <div
      ref={ref}
      data-testid={testId}
      className="cut-tools"
      onPointerDown={(e) => {
        if (e.button !== 0) return
        e.stopPropagation()
        from.current = { at: at(e), x: e.clientX, y: e.clientY }
        try {
          ref.current?.setPointerCapture?.(e.pointerId)
        } catch {
          /* not capturable */
        }
      }}
      onPointerMove={(e) => from.current && setBox(moved(e) ? boxOf(from.current.at, at(e)) : null)}
      onPointerUp={(e) => {
        const start = from.current
        if (!start) return
        const b = moved(e) ? boxOf(start.at, at(e)) : null
        from.current = null
        setBox(null)
        // A line has no inside.
        if (b && (b.w === 0 || b.h === 0)) return
        onPlace(b ? { box: b } : { point: start.at })
      }}
      onPointerCancel={() => ((from.current = null), setBox(null))}
    >
      {box && <span className="follow-box" style={css(box)} />}
      <p className="cut-says" role="status">
        {says}
      </p>
    </div>
  )
}
