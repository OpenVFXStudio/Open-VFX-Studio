// A Make again the core refused because the card's versions of some parts are not installed (409 `VariantMissing`,
// stage 3a Review Focus 5): it lists them, and offers Install <version> (only when the one missing part is the main
// denoiser of a family OVS made from Hugging Face: the library installs that part by version), else Open in the model
// library, and Use what's here (not exact). A dialog like the others (DESIGN.md §5): centred, focus on Cancel first,
// Escape closes, focus goes back.
import { useEffect, useRef } from 'react'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { installVariant, makeAgain, openModelIn } from '../recipes'
import { useStudio } from '../store'
import { Leave } from '../ui/Leave'
import { Backdrop } from '../ui/Backdrop'

export function MakeAgainDialog() {
  const ask = useStudio((s) => s.againAsk)
  const t = useT()
  const m = t.recipe.variant
  const cancelRef = useRef<HTMLButtonElement>(null)
  const back = useRef<Element | null>(null)
  useEffect(() => {
    if (!ask) return
    back.current = document.activeElement
    cancelRef.current?.focus()
  }, [ask])
  if (!ask) return <Leave>{null}</Leave>
  const close = () => {
    useStudio.setState({ againAsk: null })
    ;(back.current as HTMLElement | null)?.focus?.()
  }
  const name = ask.modelName || ask.model
  const one = ask.missing.length === 1 ? ask.missing[0]! : null
  const text = one ? m.text(name, one.part, one.variant) : m.textMany(name, formats().list(ask.missing.map((x) => `${x.part} ${x.variant}`)))
  return (
    <Leave>
      <Backdrop onClose={close}>
        <div
          role="dialog"
          aria-modal="true"
          aria-label={text}
          className="dialog confirm again-ask"
          onClick={(e) => e.stopPropagation()}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.stopPropagation()
              close()
            }
          }}
        >
          <div className="dialog-body scroll-area confirm-text">
            <p>{text}</p>
            <p className="muted">{m.hint}</p>
          </div>
          <div className="confirm-actions">
            <button ref={cancelRef} type="button" onClick={close}>
              {t.conversations.cancel}
            </button>
            <button
              type="button"
              onClick={() => {
                close()
                void makeAgain(ask.asset, 'exact', { allowNotExact: true })
              }}
            >
              {m.notExact}
            </button>
            <button
              type="button"
              className="primary"
              onClick={() => {
                close()
                if (ask.install) void installVariant(ask)
                else openModelIn(name)
              }}
            >
              {ask.install ? m.install : m.openLibrary}
            </button>
          </div>
        </div>
      </Backdrop>
    </Leave>
  )
}
