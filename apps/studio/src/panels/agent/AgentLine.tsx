// The one line under "Chat here": the agent, its state and who pays. A click opens the choice under it: which agent, its
// model, and for Claude Code how it is paid for. "Another agent" takes a start command, for people who know one.
import { useEffect, useId, useRef, useState } from 'react'
import { CHAT_AGENTS, lacks, pays, type ChatAgent } from '../../agents'
import { api } from '../../api'
import { chosenName, keyProvider, type AgentSettings, type ClaudeAuth } from '../../chat'
import { plainError } from '../../errors'
import { t, useT } from '../../i18n'
import { useStudio } from '../../store'
import { askConfirm } from '../../ui/ConfirmDialog'
import { Grow } from '../../ui/Grow'
import { AgentLogo } from './AgentLogo'
import { ModelChoice } from './ModelChoice'
import { readPrograms, signedOut, usePrograms, wrongWith } from './programs'

const toastError = (e: unknown) => useStudio.getState().showToast(plainError(e, t()))

export function AgentLine({ settings, onChange }: { settings: AgentSettings; onChange: (patch: Partial<AgentSettings>) => Promise<boolean> }) {
  const m = useT()
  const status = useStudio((s) => s.chat.status)
  const id = useId()
  const missing = lacks(settings)
  const [open, setOpen] = useState(false)
  // Without a key or a command nothing can start: the choice is open on what is missing.
  useEffect(() => {
    if (missing) setOpen(true)
  }, [missing])
  // Which agents' programs are on this computer: asked when the chat opens and again with the choice; only what is wrong
  // is said, on the line and at the end of its row.
  const programs = usePrograms((s) => s.programs)
  useEffect(readPrograms, [open])
  const wrong = (a: ChatAgent) => {
    const p = wrongWith(programs, a)
    return p && m.agentWindow.problem[p.kind].state
  }
  const line = useRef<HTMLButtonElement>(null)
  const [command, setCommand] = useState(settings.customCommand ?? '')
  useEffect(() => setCommand(settings.customCommand ?? ''), [settings.customCommand])
  const name = chosenName(settings, status.agent, m.agentWindow.anotherAgent)
  const lacksNow = missing && (status.state === 'idle' || status.state === 'error')
  // Found out before a first message did. Until it is known, the line does not say that the agent is ready.
  const cannot = !lacksNow && status.state === 'idle' ? wrong(settings.agent) : null
  const out = signedOut(programs, settings)
  const signIn = !lacksNow && !cannot && status.state === 'idle' && out
  // Back from the maker's page: it may be there now, or signed in.
  const lookAgain = !!cannot || signIn
  useEffect(() => {
    if (!lookAgain) return
    window.addEventListener('focus', readPrograms)
    return () => window.removeEventListener('focus', readPrograms)
  }, [lookAgain])
  // Ready: so it was signed in to since.
  useEffect(() => {
    if (out && status.state === 'ready') readPrograms()
  }, [out, status.state])
  const unknown = !lacksNow && status.state === 'idle' && programs === null && settings.agent !== 'custom'
  // Not started is ready too: it starts with the first message.
  const state = lacksNow || signIn ? 'needsSignIn' : cannot ? 'error' : status.state === 'idle' ? 'ready' : status.state
  const said = lacksNow ? m.agentWindow.lacks[missing] : cannot ? cannot : signIn ? m.chat.state.needsSignIn : status.problem ? m.agentWindow.problem[status.problem.kind].state : m.chat.state[status.state]

  /** Changing the agent or who pays starts it anew: work under way is asked about first. */
  const change = async (patch: Partial<AgentSettings>) => {
    const now = useStudio.getState().chat.status.state
    if ((now === 'working' || now === 'starting') && !(await askConfirm(m.agentWindow.stopsWork(name), m.agentWindow.stopAndChange, m.agentWindow.keepWorking))) return
    await onChange(patch)
  }
  const pick = (agent: ChatAgent) => {
    if (agent !== settings.agent) void change({ agent })
  }
  return (
    <div
      className="agent-choice"
      onKeyDown={(e) => {
        if (e.key === 'Escape' && open) {
          e.stopPropagation()
          setOpen(false)
          line.current?.focus()
        }
      }}
    >
      <button ref={line} type="button" className="agent-line" aria-expanded={open} aria-controls={id} title={m.agentWindow.change} onClick={() => setOpen(!open)}>
        <AgentLogo of={settings.agent} />
        <span className="agent-line-name">{name}</span>
        {!unknown && (
          <span data-testid="chat-state" className={`state state-${state}`}>
            {said}
          </span>
        )}
        <span data-testid="chat-billing" className="agent-line-pays">
          {!lacksNow && !cannot && !signIn && !status.problem && pays(settings, m)}
        </span>
        <svg className="agent-line-more" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M4 6l4 4 4-4" />
        </svg>
      </button>
      <Grow open={open} id={id} className="agent-choice-grow">
        <fieldset className="agent-choice-list">
          <legend className="sr-only">{m.agentWindow.choice}</legend>
          {CHAT_AGENTS.map((a) => (
            <div key={a} className="agent-option" data-chosen={settings.agent === a || undefined}>
              <label className="agent-option-head">
                <input type="radio" name={`${id}-agent`} checked={settings.agent === a} onChange={() => pick(a)} />
                <AgentLogo of={a} />
                <span>{a === 'claude' ? 'Claude Code' : a === 'codex' ? 'Codex' : m.agentWindow.anotherAgent}</span>
                {wrong(a) && <span className="agent-option-wrong">{wrong(a)}</span>}
              </label>
              {settings.agent === a && a !== 'custom' && (
                <div className="agent-option-more">
                  <ModelChoice agent={a} name={name} settings={settings} change={change} />
                  {a === 'claude' && <PayWith settings={settings} change={change} />}
                </div>
              )}
              {settings.agent === a && a === 'custom' && (
                <form
                  className="agent-option-more key-form"
                  onSubmit={(e) => {
                    e.preventDefault()
                    if (command.trim() !== (settings.customCommand ?? '')) void change({ customCommand: command.trim() || null })
                  }}
                >
                  <label>
                    {m.agentWindow.command}
                    <input value={command} spellCheck={false} onChange={(e) => setCommand(e.target.value)} />
                  </label>
                  <button type="submit" disabled={!command.trim() || command.trim() === settings.customCommand}>
                    {m.chat.save}
                  </button>
                </form>
              )}
            </div>
          ))}
        </fieldset>
      </Grow>
    </div>
  )
}

/** Claude Code on the user's plan, or on an API key billed per use: a choice inside its row, not an agent of its own. */
function PayWith({ settings, change }: { settings: AgentSettings; change: (patch: Partial<AgentSettings>) => Promise<void> }) {
  const m = useT()
  const id = useId()
  const [key, setKey] = useState('')
  const [other, setOther] = useState(false)
  const byKey = settings.claudeAuth === 'apiKey'
  const saved = settings.keys.anthropic
  const save = async () => {
    try {
      await api.put(`/api/agent-keys/${keyProvider('claude')}`, { key: key.trim() })
      setKey('')
      setOther(false)
      await useStudio.getState().loadAgentSettings()
    } catch (e) {
      toastError(e)
    }
  }
  return (
    <>
      <div role="radiogroup" aria-label={m.agentWindow.payWith} className="pay-with">
        {(['plan', 'apiKey'] as ClaudeAuth[]).map((a) => (
          <label key={a} data-chosen={settings.claudeAuth === a || undefined}>
            <input type="radio" name={`${id}-pay`} checked={settings.claudeAuth === a} onChange={() => void change({ claudeAuth: a })} />
            <span>{m.agentWindow.pay[a]}</span>
          </label>
        ))}
      </div>
      {byKey && <p className="hint">{m.agentWindow.billed}</p>}
      {byKey && saved && !other && (
        <button type="button" className="link" onClick={() => setOther(true)}>
          {m.agentWindow.otherKey}
        </button>
      )}
      {byKey && (!saved || other) && (
        <form
          className="key-form"
          onSubmit={(e) => {
            e.preventDefault()
            if (key.trim()) void save()
          }}
        >
          <label>
            {m.chat.apiKey}
            <input type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} />
          </label>
          <button type="submit" disabled={!key.trim()}>
            {m.chat.save}
          </button>
          <p className="hint">{m.chat.keyKept}</p>
        </form>
      )}
    </>
  )
}
