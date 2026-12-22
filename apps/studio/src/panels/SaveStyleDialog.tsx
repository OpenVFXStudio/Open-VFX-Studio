// Save as style… (File menu): a name, then the request goes to the agent, who reads the project and saves it as a style
// (the draft lands in the agent's message box; the user sends it). A dialog like the others (DESIGN.md §5): centred,
// focus moves in, Escape closes, focus goes back.
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { Leave } from '../ui/Leave'
import { Backdrop } from '../ui/Backdrop'

export function SaveStyleDialog() {
  const open = useStudio((s) => s.saveStyle)
  const t = useT()
  const m = t.styles.forProject
  const [name, setName] = useState('')
  const nameRef = useRef<HTMLInputElement>(null)
  const back = useRef<Element | null>(null)
  useEffect(() => {
    setName('')
    if (!open) return
    back.current = document.activeElement
    nameRef.current?.focus()
  }, [open])
  if (!open) return <Leave>{null}</Leave>
  const close = () => {
    useStudio.setState({ saveStyle: false })
    ;(back.current as HTMLElement | null)?.focus?.()
  }
  const submit = (e: FormEvent) => {
    e.preventDefault()
    const n = name.trim()
    if (!n) return
    useStudio.setState({ saveStyle: false })
    useStudio.getState().askAgent(m.request(n))
  }
  return (
    <Leave>
      <Backdrop onClose={close}>
        <div
          role="dialog"
          aria-modal="true"
          aria-label={m.saveTitle}
          className="dialog confirm save-look"
          onClick={(e) => e.stopPropagation()}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.stopPropagation()
              close()
            }
          }}
        >
          <h2>{m.saveTitle}</h2>
          <form onSubmit={submit}>
            <label className="gen-field">
              <span className="gen-label">{m.name}</span>
              <input ref={nameRef} type="text" aria-label={m.name} placeholder={m.namePlaceholder} maxLength={80} value={name} onChange={(e) => setName(e.target.value)} />
            </label>
            <p className="muted save-look-hint">{m.hint}</p>
            <div className="confirm-actions">
              <button type="button" onClick={close}>
                {m.cancel}
              </button>
              <button type="submit" className="primary" disabled={!name.trim()}>
                {m.ask}
              </button>
            </div>
          </form>
        </div>
      </Backdrop>
    </Leave>
  )
}
