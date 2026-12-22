// A yes-or-no question (DESIGN.md §5 dialogs: centred, backdrop, focus moves in (to Cancel), Escape is no, focus returns). One at a
// time, asked from anywhere with askConfirm(); <ConfirmDialog /> sits once in the layout.
import { useEffect, useRef } from 'react'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { Leave } from './Leave'
import { Backdrop } from './Backdrop'

/** Asks `text`; resolves true when the user picks `ok`, false on Cancel (or `cancel`'s words) or Escape. `danger`: the
 *  answer deletes or throws work away, so it is a plain button with red words, not the brand's primary (DESIGN.md §5). */
export function askConfirm(text: string, ok: string, cancel?: string, danger?: boolean): Promise<boolean> {
  return new Promise((resolve) => {
    useStudio.getState().confirm?.resolve(false)
    useStudio.setState({ confirm: { text, ok, ...(cancel ? { cancel } : {}), ...(danger ? { danger } : {}), resolve } })
  })
}

export function ConfirmDialog() {
  const ask = useStudio((s) => s.confirm)
  const m = useT()
  // Focus starts on Cancel: every question here stops work or deletes, so Enter at once must not.
  const cancelRef = useRef<HTMLButtonElement>(null)
  const back = useRef<Element | null>(null)
  useEffect(() => {
    if (!ask) return
    back.current = document.activeElement
    cancelRef.current?.focus()
  }, [ask])
  if (!ask) return <Leave>{null}</Leave>
  const answer = (yes: boolean) => {
    useStudio.setState({ confirm: null })
    ask.resolve(yes)
    ;(back.current as HTMLElement | null)?.focus?.()
  }
  return (
    <Leave>
      <Backdrop onClose={() => answer(false)}>
        <div
          role="dialog"
          aria-modal="true"
          aria-label={ask.text}
          className="dialog confirm"
          onClick={(e) => e.stopPropagation()}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.stopPropagation()
              answer(false)
            }
          }}
        >
          <div className="dialog-body scroll-area confirm-text">
            <p>{ask.text}</p>
          </div>
          <div className="confirm-actions">
            <button ref={cancelRef} type="button" onClick={() => answer(false)}>
              {ask.cancel ?? m.conversations.cancel}
            </button>
            <button type="button" className={ask.danger ? 'danger' : 'primary'} onClick={() => answer(true)}>
              {ask.ok}
            </button>
          </div>
        </div>
      </Backdrop>
    </Leave>
  )
}
