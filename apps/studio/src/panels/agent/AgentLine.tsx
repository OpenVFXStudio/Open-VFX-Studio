// The one line over the conversation: the agent, the model that answers and its state. It chooses nothing itself: a click
// opens the agent's settings (AgentOptions.tsx), as the button at the window's top right does.
import { useEffect } from 'react'
import { lacks } from '../../agents'
import { byApiKey, chosenName, type AgentSettings } from '../../chat'
import { useT } from '../../i18n'
import { useStudio } from '../../store'
import { AgentLogo } from './AgentLogo'
import { keptModel, readPrograms, signedOut, usePrograms, wrongWith } from './programs'

export function AgentLine({ settings, onOptions }: { settings: AgentSettings; onOptions?: () => void }) {
  const m = useT()
  const status = useStudio((s) => s.chat.status)
  const missing = lacks(settings)
  // Which agents' programs are on this computer: asked when the chat opens; only what is wrong is said.
  const { programs, models } = usePrograms()
  useEffect(readPrograms, [])
  const name = chosenName(settings, status.agent, m.agentWindow.anotherAgent)
  const lacksNow = missing && (status.state === 'idle' || status.state === 'error')
  // Found out before a first message did. Until it is known, the line does not say that the agent is ready.
  const wrong = !lacksNow && status.state === 'idle' ? wrongWith(programs, settings.agent) : null
  const cannot = wrong && m.agentWindow.problem[wrong.kind].state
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
  // The status keeps the model of the agent that ran last.
  const model = (status.agent === name && status.model) || keptModel(settings, models)?.name

  return (
    <button type="button" className="agent-line" title={m.agentWindow.options} onClick={onOptions}>
      <AgentLogo of={settings.agent} />
      <span className="agent-line-name">{name}</span>
      <span data-testid="chat-model" className="agent-line-more">
        {model}
      </span>
      {/* Only what costs with every message; a plan is said in the settings. */}
      <span data-testid="chat-billing" className="agent-line-more">
        {!lacksNow && byApiKey(settings) && m.agentWindow.pays.key}
      </span>
      {!unknown && (
        <span data-testid="chat-state" className={`state state-${state}`}>
          {said}
        </span>
      )}
    </button>
  )
}
