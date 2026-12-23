// The file that goes in a clip's place is shorter than what the clip shows: end the clip with it, or play it slower.
import { useEffect, useRef } from 'react'
import { createPortal } from 'react-dom'
import { useT } from '../i18n'
import { displayName } from '../media'
import { useStudio } from '../store'
import { Backdrop } from '../ui/Backdrop'
import { Leave } from '../ui/Leave'
import { closeExchange, exchange, useExchange, type TooShort } from './exchange'

export function ExchangeDialog() {
  const short = useExchange((s) => s.short)
  return <Leave>{short && <Dialog {...short} />}</Leave>
}

function Dialog({ item, asset, need, have, slow }: TooShort) {
  const m = useT()
  const project = useStudio((s) => s.project)
  const go = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    const back = document.activeElement as HTMLElement | null
    go.current?.focus()
    return () => back?.focus?.()
  }, [])
  const file = project?.assets[asset]
  if (!project || !file) return null
  const long = (frames: number) => m.words.cut.seconds(Math.round((frames / project.fps) * 10) / 10)
  const use = (how: 'cut' | 'slow') => {
    closeExchange()
    exchange(item, asset, how)
  }
  return createPortal(
    <Backdrop onClose={closeExchange}>
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="exchange-title"
        aria-describedby="exchange-why"
        className="dialog confirm"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key !== 'Escape') return
          e.stopPropagation()
          closeExchange()
        }}
      >
        <h2 id="exchange-title">{m.pasted.exchange.short}</h2>
        <p id="exchange-why">
          {m.pasted.exchange.lengths(displayName(file), long(have), long(need))}
        </p>
        <div className="confirm-actions">
          <button type="button" onClick={closeExchange}>
            {m.conversations.cancel}
          </button>
          {slow && (
            <button type="button" onClick={() => use('slow')}>
              {m.pasted.exchange.slow}
            </button>
          )}
          <button ref={go} type="button" className="primary" onClick={() => use('cut')}>
            {m.pasted.exchange.cut}
          </button>
        </div>
      </div>
    </Backdrop>,
    document.body,
  )
}
