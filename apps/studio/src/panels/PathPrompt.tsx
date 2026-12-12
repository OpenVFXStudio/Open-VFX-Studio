import { useState, type FormEvent } from 'react'
import { perform, typedPaths } from '../actions'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { Leave } from '../ui/Leave'

/** The typed-path prompt (outside the desktop app, which uses the system pickers instead). */
export function PathPrompt() {
  const kind = useStudio((s) => s.pathPrompt)
  const [value, setValue] = useState('')
  const m = useT()
  if (!kind) return <Leave>{null}</Leave>
  const close = () => {
    useStudio.getState().setPathPrompt(null)
    setValue('')
  }
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    const paths = typedPaths(kind, value)
    if (paths.length && (await perform(kind, paths))) close()
  }
  return (
    <Leave>
      <form data-testid="path-prompt" onSubmit={(e) => void submit(e)} className="prompt">
        <input autoFocus aria-label={m.actions.hint[kind]} placeholder={m.actions.hint[kind]} value={value} onChange={(e) => setValue(e.target.value)} />
        <button type="submit">{m.actions.label[kind]}</button>
        <button type="button" onClick={close}>{m.actions.cancel}</button>
      </form>
    </Leave>
  )
}
