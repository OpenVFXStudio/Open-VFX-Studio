// The licence check before a render (plan 2c, Decision 16): what the video's models and add-ons allow, with the credit
// lines to copy. Render anyway goes on, Cancel stops. Asked from startAction('render') with askLicences().
import { useEffect, useRef, useState } from 'react'
import { useT } from '../i18n'
import { useStudio, type LicenceNotes } from '../store'
import { LicenceBadge, licenceName } from '../ui/LicenceBadge'
import { Leave } from '../ui/Leave'
import { Backdrop } from '../ui/Backdrop'

/** Shows the notes and resolves true for Render anyway, false for Cancel or Escape. */
export function askLicences(notes: LicenceNotes): Promise<boolean> {
  return new Promise((resolve) => {
    useStudio.getState().licenceCheck?.resolve(false)
    useStudio.setState({ licenceCheck: { notes, resolve } })
  })
}

/** True when the notes have something to show: a warning or a credit. */
export const hasLicenceNews = (n: LicenceNotes): boolean => n.items.length > 0 || n.credits.length > 0

// The page opens in the system browser: the desktop shell sends window.open there (as Settings › Accounts does).
const openPage = (url: string) => window.open(url, '_blank', 'noopener,noreferrer')

export function LicenceCheckDialog() {
  const ask = useStudio((s) => s.licenceCheck)
  const all = useT()
  const m = all.licence
  const [copied, setCopied] = useState(false)
  const [copyFailed, setCopyFailed] = useState(false)
  // Focus starts on Cancel, as in every question that starts work (DESIGN.md §5).
  const cancelRef = useRef<HTMLButtonElement>(null)
  const back = useRef<Element | null>(null)
  useEffect(() => {
    if (!ask) return
    setCopied(false)
    setCopyFailed(false)
    back.current = document.activeElement
    cancelRef.current?.focus()
  }, [ask])
  if (!ask) return <Leave>{null}</Leave>
  const { items, credits } = ask.notes
  const answer = (go: boolean) => {
    useStudio.setState({ licenceCheck: null })
    ask.resolve(go)
    ;(back.current as HTMLElement | null)?.focus?.()
  }
  const copy = () => {
    setCopied(false)
    setCopyFailed(false)
    const clip = navigator.clipboard
    if (!clip) return setCopyFailed(true)
    void Promise.resolve(clip.writeText(credits.join('\n')))
      .then(() => setCopied(true))
      .catch(() => setCopyFailed(true))
  }
  return (
    <Leave>
      <Backdrop onClose={() => answer(false)}>
        <div
          role="dialog"
          aria-modal="true"
          aria-label={m.title}
          className="dialog licence-check"
          onClick={(e) => e.stopPropagation()}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.stopPropagation()
              answer(false)
            }
          }}
        >
          <h2>{m.title}</h2>
          {/* The list scrolls; the title and the answers stay put, and so does the rim (DESIGN.md §4). */}
          <div className="dialog-body scroll-area">
            {items.length > 0 && (
              <ul className="licence-items">
                {items.map((it) => (
                  <li key={`${it.name}\n${it.page ?? ''}`}>
                    <div className="licence-item-head">
                      <strong>{it.name}</strong>
                      <LicenceBadge label={it.label} />
                    </div>
                    <p className="settings-hint">{m.why[it.why] ?? m.why.unknown}</p>
                    {it.page && /^https?:\/\//i.test(it.page) ? (
                      <button type="button" className="link" aria-label={`${m.openPage}: ${licenceName(it.licence, all)}`} onClick={() => openPage(it.page!)}>
                        {licenceName(it.licence, all)}
                      </button>
                    ) : (
                      <p className="settings-hint">{licenceName(it.licence, all)}</p>
                    )}
                  </li>
                ))}
              </ul>
            )}
            {credits.length > 0 && (
              <section className="licence-credits" aria-label={m.credits}>
                <h3>{m.credits}</h3>
                <pre>{credits.join('\n')}</pre>
                <div className="actions">
                  <button type="button" onClick={copy}>
                    {m.copy}
                  </button>
                  {copied && <span className="hint">{m.copied}</span>}
                  {copyFailed && (
                    <span className="hint" role="alert">
                      {m.copyFailed}
                    </span>
                  )}
                </div>
              </section>
            )}
          </div>
          <div className="confirm-actions">
            <button ref={cancelRef} type="button" onClick={() => answer(false)}>
              {m.cancel}
            </button>
            <button type="button" className="primary" onClick={() => answer(true)}>
              {m.renderAnyway}
            </button>
          </div>
        </div>
      </Backdrop>
    </Leave>
  )
}
