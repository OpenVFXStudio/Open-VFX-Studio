// Make with agent: the line where the user says what they want made, and its button. What is typed goes to the agent as a
// whole request (agentRequest.ts); OVS itself makes nothing here.
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { giveToAgent, type AgentRequest } from '../../agentRequest'
import { useT } from '../../i18n'
import '../../styles/make-line.css'

type Ask = {
  /** What is asked for, to a screen reader; `example` stands in the empty line. */
  label: string
  example: string
  /** The request for what was typed, made as it is sent. */
  request: (what: string) => AgentRequest
}

export function MakeLine({ label, example, request, onClose }: Ask & { onClose: () => void }) {
  const m = useT()
  const [what, setWhat] = useState('')
  const [busy, setBusy] = useState(false)
  const line = useRef<HTMLInputElement>(null)
  useEffect(() => line.current?.focus(), [])
  const send = async (e: FormEvent) => {
    e.preventDefault()
    if (busy || !what.trim()) return
    setBusy(true)
    if (await giveToAgent(request(what.trim()))) onClose()
    else setBusy(false)
  }
  return (
    <form
      className="make-line"
      onSubmit={(e) => void send(e)}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || e.nativeEvent.isComposing) return
        e.stopPropagation()
        onClose()
      }}
    >
      <input ref={line} type="text" aria-label={label} placeholder={example} maxLength={500} value={what} readOnly={busy} onChange={(e) => setWhat(e.target.value)} />
      <button type="submit" className="primary" disabled={busy || !what.trim()}>
        {m.chat.send}
      </button>
    </form>
  )
}

/** The button with its line under it. `ready`: false where there is nothing to make it for (it says so itself). */
export function MakeWithAgent({ name, disabled, ready, ...ask }: Ask & { name: string; disabled?: boolean; ready?: () => boolean }) {
  const [open, setOpen] = useState(false)
  const button = useRef<HTMLButtonElement>(null)
  return (
    <div className="make-with-agent">
      <button ref={button} type="button" title={ask.label} aria-expanded={open} disabled={disabled} onClick={() => setOpen(!open && (ready?.() ?? true))}>
        {name}
      </button>
      {open && (
        <MakeLine
          {...ask}
          onClose={() => {
            setOpen(false)
            button.current?.focus()
          }}
        />
      )}
    </div>
  )
}
