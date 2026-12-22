// On the preview while something to follow is pointed at: a box is dragged around it, or a click says "this".
import { useEffect, useRef, useState } from 'react'
import { itemEnd } from '@ovs/project'
import { cutItem } from '../cut/state'
import { useT } from '../i18n'
import { useStudio, type FrameBox } from '../store'
import { follow, useFollow } from './follow'
import '../styles/cut.css'
import '../styles/track.css'

/** How far a drag goes before it is one, in pixels of the screen. */
const MOVED_PX = 3
type Pt = { x: number; y: number }
const within = (v: number) => Math.min(1, Math.max(0, v))
const boxOf = (a: Pt, b: Pt): FrameBox => ({ x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) })
const css = (b: FrameBox) => ({ left: `${b.x * 100}%`, top: `${b.y * 100}%`, width: `${b.w * 100}%`, height: `${b.h * 100}%` })

export function FollowPoint() {
  const m = useT()
  const pointing = useFollow((s) => s.pointing)
  useStudio((s) => s.sequences)
  useStudio((s) => s.selection)
  const playhead = useStudio((s) => s.playhead)
  const busy = useStudio((s) => s.controlEdit !== null || s.vfxPick !== null)
  const ref = useRef<HTMLDivElement>(null)
  const from = useRef<{ at: Pt; x: number; y: number } | null>(null)
  const [box, setBox] = useState<FrameBox | null>(null)
  const f = cutItem(useStudio.getState())
  const id = f?.item.id
  // It is for the item it was taken up for.
  useEffect(() => {
    if (pointing && pointing.target.item !== id) useFollow.setState({ pointing: null })
  }, [pointing, id])
  useEffect(() => {
    if (!pointing) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      e.stopPropagation()
      useFollow.setState({ pointing: null })
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [pointing])
  if (!pointing || !f || busy || pointing.target.item !== id || playhead < f.item.start || playhead >= itemEnd(f.item)) return null
  const at = (e: { clientX: number; clientY: number }): Pt => {
    const b = ref.current!.getBoundingClientRect()
    return { x: within((e.clientX - b.left) / (b.width || 1)), y: within((e.clientY - b.top) / (b.height || 1)) }
  }
  const moved = (e: { clientX: number; clientY: number }) => !!from.current && Math.hypot(e.clientX - from.current.x, e.clientY - from.current.y) >= MOVED_PX
  return (
    <div
      ref={ref}
      data-testid="follow-point"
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
        void follow(pointing.target, pointing.method, b ? { box: b } : { point: start.at })
      }}
      onPointerCancel={() => ((from.current = null), setBox(null))}
    >
      {box && <span className="follow-box" style={css(box)} />}
      <p className="cut-says" role="status">
        {m.track.follow.point}
      </p>
    </div>
  )
}
