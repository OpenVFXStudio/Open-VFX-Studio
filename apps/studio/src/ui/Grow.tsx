// Things grow open (DESIGN.md §9): what opens in place (a section, a card's extra lines, the code under a technique)
// grows from nothing to its height while its content fades in (180 ms), and shrinks back when it closes (120 ms), then
// leaves the page. The height comes from the grid (rows 0fr → 1fr), so nothing is measured. Reduced motion: it simply
// appears and goes. Native <details> get the same through CSS (::details-content in styles.css).
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { DUR_BASE, DUR_FAST, motionOn } from './motion'

type Phase = 'opening' | 'open' | 'closing'

export function Grow({ open, children, className, id }: { open: boolean; children: ReactNode; className?: string; id?: string }) {
  // Open from the start (it came with its parent): no animation.
  const [phase, setPhase] = useState<Phase | null>(open ? 'open' : null)
  const [was, setWas] = useState(open)
  if (open !== was) {
    setWas(open)
    if (open) setPhase(motionOn() ? 'opening' : 'open')
    else if (phase) setPhase(motionOn() ? 'closing' : null)
  }
  useEffect(() => {
    if (phase !== 'opening' && phase !== 'closing') return
    const t = setTimeout(() => setPhase(phase === 'opening' ? 'open' : null), phase === 'opening' ? DUR_BASE : DUR_FAST)
    return () => clearTimeout(t)
  }, [phase])
  // Closing, it is out of reach of the keyboard and the pointer.
  const ref = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    if (ref.current) ref.current.inert = phase === 'closing'
  }, [phase])
  if (!phase) return null
  return (
    <div ref={ref} id={id} className={`grow${className ? ` ${className}` : ''}`} data-state={phase} aria-hidden={phase === 'closing' || undefined}>
      <div className="grow-inner">{children}</div>
    </div>
  )
}
