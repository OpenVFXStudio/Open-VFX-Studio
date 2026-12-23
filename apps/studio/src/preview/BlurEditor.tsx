// The box of the selected blur item over the preview (spec 2026-12-12-hide-track-blur-area): drag inside it to move
// it, a corner to resize it, anywhere else on the picture to draw a new one. Each drag is one edit; Escape leaves.
import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import type { BlurItem, BlurRegion } from '@ovs/project'
import { clampRegion } from '../blur'
import { useT } from '../i18n'
import { agentBusy, useStudio } from '../store'
import { takesEscape } from './toolEscape'

type Corner = 'nw' | 'ne' | 'sw' | 'se'
type Drag = { mode: 'move' | 'draw' | Corner; x0: number; y0: number; from: BlurRegion }

/** The selected item when it is a blur item of the current sequence. */
function useSelectedBlur(): BlurItem | null {
  return useStudio((s) => {
    const seq = s.currentSequence ? s.sequences.get(s.currentSequence) : undefined
    if (!seq || s.selection.length !== 1) return null
    for (const t of seq.tracks) for (const i of t.items) if (i.id === s.selection[0] && i.type === 'blur') return i
    return null
  })
}

export function BlurEditor() {
  const item = useSelectedBlur()
  const project = useStudio((s) => s.project)
  const sequence = useStudio((s) => s.currentSequence)
  const held = useStudio(agentBusy)
  const ref = useRef<HTMLDivElement>(null)
  const drag = useRef<Drag | null>(null)
  const [draft, setDraft] = useState<BlurRegion | null>(null)
  const m = useT()

  useEffect(() => {
    if (!item) return
    const onKey = (e: KeyboardEvent) => {
      if (!drag.current && takesEscape(e)) useStudio.getState().setSelection([])
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [item])

  if (!item || !project || !sequence) return null
  const { width: W, height: H } = project
  const r = draft ?? item.region

  /** The pointer in project pixels. */
  const at = (e: { clientX: number; clientY: number }) => {
    const b = ref.current!.getBoundingClientRect()
    return { x: ((e.clientX - b.left) / (b.width || 1)) * W, y: ((e.clientY - b.top) / (b.height || 1)) * H }
  }
  const down = (e: ReactPointerEvent) => {
    if (e.button !== 0 || held) return
    e.stopPropagation()
    const p = at(e)
    const handle = (e.target as HTMLElement).closest?.('[data-handle]')?.getAttribute('data-handle') as Drag['mode'] | null
    drag.current = { mode: handle ?? 'draw', x0: p.x, y0: p.y, from: item.region }
    try {
      ref.current?.setPointerCapture?.(e.pointerId)
    } catch {
      /* not capturable */
    }
  }
  const move = (e: ReactPointerEvent) => {
    const d = drag.current
    if (d) setDraft(regionFor(d, at(e)))
  }
  const up = (e: ReactPointerEvent) => {
    const d = drag.current
    drag.current = null
    if (!d) return
    const p = at(e)
    // A click without a drag changes nothing (a box needs a few pixels).
    const moved = Math.abs(p.x - d.x0) + Math.abs(p.y - d.y0) >= Math.max(4, W / 400)
    const r2 = moved ? regionFor(d, p) : null
    setDraft(null)
    if (!r2 || (r2.x === item.region.x && r2.y === item.region.y && r2.w === item.region.w && r2.h === item.region.h)) return
    void useStudio.getState().applyLocal([{ op: 'setItem', sequence, item: item.id, patch: { region: r2 }, expect: item.version }])
  }
  const regionFor = (d: Drag, p: { x: number; y: number }): BlurRegion => {
    const dx = p.x - d.x0
    const dy = p.y - d.y0
    const f = d.from
    if (d.mode === 'move') return clampRegion({ ...f, x: f.x + dx, y: f.y + dy }, W, H)
    if (d.mode === 'draw') return clampRegion({ x: Math.min(d.x0, p.x), y: Math.min(d.y0, p.y), w: Math.abs(dx), h: Math.abs(dy) }, W, H)
    // A corner moves; the opposite one stays.
    const left = d.mode === 'nw' || d.mode === 'sw' ? f.x + dx : f.x
    const right = d.mode === 'ne' || d.mode === 'se' ? f.x + f.w + dx : f.x + f.w
    const top = d.mode === 'nw' || d.mode === 'ne' ? f.y + dy : f.y
    const bottom = d.mode === 'sw' || d.mode === 'se' ? f.y + f.h + dy : f.y + f.h
    return clampRegion({ x: Math.min(left, right), y: Math.min(top, bottom), w: Math.abs(right - left), h: Math.abs(bottom - top) }, W, H)
  }

  const pct = (v: number, of: number) => `${(v / of) * 100}%`
  return (
    <div ref={ref} data-testid="blur-editor" className="blur-editor" onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={() => ((drag.current = null), setDraft(null))}>
      <div
        data-testid="blur-rect"
        data-handle="move"
        className="blur-rect"
        role="img"
        aria-label={m.timeline.blurKind[item.kind]}
        style={{ left: pct(r.x, W), top: pct(r.y, H), width: pct(r.w, W), height: pct(r.h, H) }}
      >
        {(['nw', 'ne', 'sw', 'se'] as const).map((c) => (
          <span key={c} data-handle={c} className={`blur-handle ${c}`} />
        ))}
      </div>
    </div>
  )
}
