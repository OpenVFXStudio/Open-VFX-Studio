// Save as technique… (model engine stage 3c, Decision 9), from a pipeline result's recipe card or its context menu: a
// name and an optional description, then the card's code, models and add-ons are kept as a technique with a form made
// from the card's inputs. A name that is taken asks, in the same dialog, to save it as that technique's next version
// (the one before is kept), with the description it had to keep or change. A dialog like the others (DESIGN.md §5): centred, focus moves in, Escape closes, focus
// goes back.
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useT } from '../i18n'
import { saveTechnique } from '../techniques'
import { useStudio } from '../store'
import { Leave } from '../ui/Leave'
import { Reason } from '../ui/Reason'
import { Backdrop } from '../ui/Backdrop'

export function SaveTechniqueDialog() {
  const ask = useStudio((s) => s.saveTechnique)
  const m = useT().techniques
  const [name, setName] = useState('')
  const [description, setDescription] = useState('')
  const [exists, setExists] = useState<{ name: string; version: number } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const nameRef = useRef<HTMLInputElement>(null)
  const cancelRef = useRef<HTMLButtonElement>(null)
  const back = useRef<Element | null>(null)
  useEffect(() => {
    setName('')
    setDescription('')
    setExists(null)
    setError(null)
    setBusy(false)
    if (!ask) return
    back.current = document.activeElement
    nameRef.current?.focus()
  }, [ask])
  // The question about a taken name starts on Cancel.
  useEffect(() => {
    if (exists) cancelRef.current?.focus()
  }, [exists])
  if (!ask) return <Leave>{null}</Leave>
  const close = () => {
    useStudio.setState({ saveTechnique: null })
    ;(back.current as HTMLElement | null)?.focus?.()
  }
  const send = async (overwrite: boolean) => {
    const n = name.trim()
    if (!n || busy) return
    setBusy(true)
    setError(null)
    const r = await saveTechnique(ask.asset, n, description.trim(), overwrite)
    setBusy(false)
    if ('saved' in r) {
      close()
      useStudio.getState().showToast(m.saved(r.saved.name || n))
    } else if ('exists' in r) {
      // A new version starts from the description the technique has (unless one was written here).
      if (!description.trim() && r.exists.description) setDescription(r.exists.description)
      setExists(r.exists)
    } else setError(r.error)
  }
  const descriptionField = (
    <label className="gen-field">
      <span className="gen-label">{m.description}</span>
      <textarea aria-label={m.description} rows={2} maxLength={1000} value={description} onChange={(e) => setDescription(e.target.value)} />
    </label>
  )
  // In both steps: a new version can be refused too.
  const failure = error && (
    <p className="error-text" role="alert">
      <Reason said={error} />
    </p>
  )
  const submit = (e: FormEvent) => {
    e.preventDefault()
    void send(false)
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
          {exists ? (
            <>
              <p>{m.exists(exists.name, exists.version)}</p>
              {descriptionField}
              {failure}
              <div className="confirm-actions">
                <button ref={cancelRef} type="button" onClick={() => setExists(null)}>
                  {m.cancel}
                </button>
                <button type="button" className="primary" disabled={busy} onClick={() => void send(true)}>
                  {m.saveVersion(exists.version + 1)}
                </button>
              </div>
            </>
          ) : (
            <form onSubmit={submit}>
              <label className="gen-field">
                <span className="gen-label">{m.name}</span>
                <input ref={nameRef} type="text" aria-label={m.name} placeholder={m.namePlaceholder} maxLength={80} value={name} onChange={(e) => setName(e.target.value)} />
              </label>
              {descriptionField}
              <p className="muted save-look-hint">{m.saveHint}</p>
              {failure}
              <div className="confirm-actions">
                <button type="button" onClick={close}>
                  {m.cancel}
                </button>
                <button type="submit" className="primary" disabled={!name.trim() || busy}>
                  {m.saveOk}
                </button>
              </div>
            </form>
          )}
        </div>
      </Backdrop>
    </Leave>
  )
}
