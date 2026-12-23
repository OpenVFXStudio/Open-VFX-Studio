// The dialog of Paste settings: which parts of the copied clip go on the chosen ones. Once in the layout.
import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { Backdrop } from '../ui/Backdrop'
import { Leave } from '../ui/Leave'
import '../styles/paste.css'
import { closePasteSettings, keepTicks, keptTicks, pasteTicked, pasteable, TICKS, usePasteSettings, type Tick } from './pasteSettings'

export function PasteDialog() {
  const open = usePasteSettings((s) => s.open)
  return <Leave>{open && <Dialog />}</Leave>
}

function Dialog() {
  const m = useT()
  const [ticks, setTicks] = useState<ReadonlySet<Tick>>(keptTicks)
  const can = pasteable(useStudio(), ticks)
  const go = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    const back = document.activeElement as HTMLElement | null
    go.current?.focus()
    return () => back?.focus?.()
  }, [])
  const toggle = (tick: Tick, on: boolean) => {
    const next = new Set(ticks)
    if (on) next.add(tick)
    else next.delete(tick)
    setTicks(next)
    keepTicks(next)
  }
  const paste = () => {
    closePasteSettings()
    pasteTicked(ticks)
  }
  return createPortal(
    <Backdrop onClose={closePasteSettings}>
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="paste-settings-title"
        className="dialog paste-settings"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          closePasteSettings()
        }}
      >
        <h2 id="paste-settings-title">{m.pasted.title}</h2>
        <div className="dialog-body scroll-area">
          {TICKS.map((tick) => (
            <label key={tick} className={can.has(tick) ? undefined : 'off'}>
              <input type="checkbox" checked={ticks.has(tick) && can.has(tick)} disabled={!can.has(tick)} onChange={(e) => toggle(tick, e.target.checked)} />
              <span className="name">{m.pasted.parts[tick]}</span>
              {tick === 'speed' && <span className="what">{m.pasted.length}</span>}
            </label>
          ))}
        </div>
        <div className="confirm-actions">
          <button type="button" onClick={closePasteSettings}>
            {m.conversations.cancel}
          </button>
          <button ref={go} type="button" className="primary" disabled={![...ticks].some((t) => t !== 'keys' && can.has(t))} onClick={paste}>
            {m.pasted.go}
          </button>
        </div>
      </div>
    </Backdrop>,
    document.body,
  )
}
