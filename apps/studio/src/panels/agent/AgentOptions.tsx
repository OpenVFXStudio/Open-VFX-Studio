// The agent's settings: what the agent window shows after the button at its top right (AgentDock), in place of the
// conversation. Which agent works here, its model, how much it thinks, and who pays: one line each, all to be seen at once.
// Each choice counts at once; there is nothing to save but a key and the start command of "Another agent".
import { useEffect, useId, useState } from 'react'
import { CHAT_AGENTS, pays } from '../../agents'
import { api } from '../../api'
import { PROGRAM_NAME, chosenName, keyProvider, type AgentSettings, type ClaudeAuth } from '../../chat'
import { plainError } from '../../errors'
import { t, useT } from '../../i18n'
import { useStudio } from '../../store'
import { askConfirm } from '../../ui/ConfirmDialog'
import { AgentLogo } from './AgentLogo'
import { ModelChoice } from './ModelChoice'
import { readPrograms, signedOut, usePrograms, wrongWith } from './programs'

const toastError = (e: unknown) => useStudio.getState().showToast(plainError(e, t()))
export type Change = (patch: Partial<AgentSettings>) => Promise<void>

export function AgentOptions() {
  const m = useT()
  const id = useId()
  const settings = useStudio((s) => s.agentSettings)
  const ran = useStudio((s) => s.chat.status.agent)
  const programs = usePrograms((s) => s.programs)
  useEffect(() => {
    void useStudio.getState().loadAgentSettings().catch(() => undefined)
    readPrograms()
    // Back from the maker's page or a sign-in.
    window.addEventListener('focus', readPrograms)
    return () => window.removeEventListener('focus', readPrograms)
  }, [])
  if (!settings) return null
  const name = chosenName(settings, ran, m.agentWindow.anotherAgent)

  /** Changing the agent, its model or who pays starts it anew: work under way is asked about first. */
  const change: Change = async (patch) => {
    const now = useStudio.getState().chat.status.state
    if ((now === 'working' || now === 'starting') && !(await askConfirm(m.agentWindow.stopsWork(name), m.agentWindow.stopAndChange, m.agentWindow.keepWorking))) return
    await useStudio.getState().saveAgentSettings(patch)
  }
  // What the one picked needs before it can work, as far as is known. Not of the others: that is seen when one is picked.
  const wrong = wrongWith(programs, settings.agent)
  const needs = wrong ? m.agentWindow.problem[wrong.kind].state : signedOut(programs, settings) ? m.chat.state.needsSignIn : null
  return (
    <div className="agent-options scroll-area">
      <fieldset className="agent-which" aria-label={m.agentWindow.choice}>
        {CHAT_AGENTS.map((a) => (
          <label key={a} className="agent-option" data-chosen={settings.agent === a || undefined}>
            <input type="radio" name={`${id}-agent`} checked={settings.agent === a} onChange={() => void change({ agent: a })} />
            <AgentLogo of={a} />
            <span>{a === 'custom' ? m.agentWindow.anotherAgent : PROGRAM_NAME[a]}</span>
          </label>
        ))}
      </fieldset>
      {needs && (
        <p className="hint" data-testid="agent-needs">
          {needs}
        </p>
      )}
      {settings.agent === 'custom' ? (
        <StartCommand settings={settings} change={change} />
      ) : (
        <>
          <ModelChoice key={settings.agent} agent={settings.agent} name={name} settings={settings} change={change} />
          {settings.agent === 'claude' ? (
            <PayWith settings={settings} change={change} />
          ) : (
            <div className="agent-row">
              <span>{m.agentWindow.payWith}</span>
              <span>{pays(settings, m)}</span>
            </div>
          )}
        </>
      )}
    </div>
  )
}

/** "Another agent", for people who know one: the command that starts it. */
function StartCommand({ settings, change }: { settings: AgentSettings; change: Change }) {
  const m = useT()
  const [command, setCommand] = useState(settings.customCommand ?? '')
  useEffect(() => setCommand(settings.customCommand ?? ''), [settings.customCommand])
  return (
    <form
      className="key-form"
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
  )
}

/** Claude Code on the user's plan, or on an API key billed per use. Not an agent of its own. */
function PayWith({ settings, change }: { settings: AgentSettings; change: Change }) {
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
      <div className="agent-row">
        <span aria-hidden="true">{m.agentWindow.payWith}</span>
        <div role="radiogroup" aria-label={m.agentWindow.payWith} className="pay-with">
          {(['plan', 'apiKey'] as ClaudeAuth[]).map((a) => (
            <label key={a} data-chosen={settings.claudeAuth === a || undefined}>
              <input type="radio" name={`${id}-pay`} checked={settings.claudeAuth === a} onChange={() => void change({ claudeAuth: a })} />
              <span>{m.agentWindow.pay[a]}</span>
            </label>
          ))}
        </div>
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
