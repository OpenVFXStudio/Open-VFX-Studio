// The update strip ("OVS x is ready", Update / Later; on a Mac "OVS x is out", Download page / Later) and the what's-new dialog after an update (spec:
// 2026-12-08-in-app-updates-design.md). A question, so the strip has the amber edge (DESIGN.md §5).
import { useEffect, useRef } from 'react'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { closeWhatsNew, installUpdate, openDownloadPage, watchUpdates } from '../updates'
import { Leave, useFocusBack } from '../ui/Leave'
import { NoticeCard } from '../ui/NoticeCard'
import { Backdrop } from '../ui/Backdrop'

export function UpdateNotice() {
  const m = useT()
  const update = useStudio((s) => s.update)
  const later = useStudio((s) => s.updateLater)
  const news = useStudio((s) => s.whatsNew)
  useEffect(() => watchUpdates(), [])
  return (
    <>
      <Leave>
        {(update.kind === 'ready' || update.kind === 'available') && !later && (
          <NoticeCard
            label={m.updates.region}
            tone="ask"
            className="update-notice"
            text={update.kind === 'ready' ? m.updates.ready(update.version) : m.updates.available(update.version)}
            actions={
              <>
                <button type="button" className="primary" onClick={update.kind === 'ready' ? installUpdate : openDownloadPage}>
                  {update.kind === 'ready' ? m.updates.restart : m.updates.page}
                </button>
                <button type="button" onClick={() => useStudio.setState({ updateLater: true })}>
                  {m.updates.later}
                </button>
              </>
            }
          />
        )}
      </Leave>
      <Leave>{news && <WhatsNew version={news.version} notes={news.notes} />}</Leave>
    </>
  )
}

function WhatsNew({ version, notes }: { version: string; notes: string }) {
  const m = useT()
  const ref = useRef<HTMLButtonElement>(null)
  const box = useRef<HTMLDivElement>(null)
  useFocusBack(box, () => ref.current)
  const title = m.updates.whatsNew(version)
  return (
    <Backdrop onClose={closeWhatsNew}>
      <div ref={box} role="dialog" aria-modal="true" aria-label={title} className="dialog whats-new" onClick={(e) => e.stopPropagation()} onKeyDown={(e) => e.key === 'Escape' && closeWhatsNew()}>
        <h2>{title}</h2>
        <div className="whats-new-notes scroll-area">{notes || m.updates.noNotes}</div>
        <div className="confirm-actions">
          <button ref={ref} type="button" onClick={closeWhatsNew}>
            {m.updates.close}
          </button>
        </div>
      </div>
    </Backdrop>
  )
}
