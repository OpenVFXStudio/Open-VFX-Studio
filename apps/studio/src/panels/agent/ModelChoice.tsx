// The model of the agent here: Automatic (the person's own setting for the program), or one the program says the account
// can use. Asked when the settings open: the program is started for the answer. The last answer stands meanwhile.
import { useEffect, useId, useState } from 'react'
import { api } from '../../api'
import { MODEL_FIELD, type AgentModel, type AgentSettings } from '../../chat'
import { useT } from '../../i18n'
import { useStudio } from '../../store'
import { Skeleton } from '../../ui/Skeleton'
import type { Change } from './AgentOptions'
import { keepModels, usePrograms } from './programs'

export function ModelChoice({ agent, name, settings, change }: { agent: keyof typeof MODEL_FIELD; name: string; settings: AgentSettings; change: Change }) {
  const m = useT()
  const id = useId()
  const known = usePrograms((s) => s.models[agent])
  const [asking, setAsking] = useState(false)
  const here = usePrograms((s) => s.programs?.[agent]?.state === 'ready')
  // Who pays may change what there is.
  const byKey = agent === 'claude' ? settings.claudeAuth === 'apiKey' && settings.keys.anthropic : settings.keys.openai
  const plan = agent === 'claude' && settings.claudeAuth === 'plan'
  useEffect(() => {
    if (!here) return
    let gone = false
    setAsking(true)
    void api
      .get<{ models?: AgentModel[] }>(`/api/chat/models?agent=${agent}`)
      .then((r) => gone || keepModels(agent, r.models ?? []))
      // Not to be had: Automatic and the one kept are still there.
      .catch(() => {})
      .finally(() => gone || setAsking(false))
    return () => {
      gone = true
    }
  }, [agent, here, byKey, plan])

  const models = known ?? []
  const kept = settings[MODEL_FIELD[agent]] ?? null
  // The one in use, of this agent and not of the one before.
  const using = useStudio(({ chat: { status: s } }) => (s.agent === name && (s.state === 'ready' || s.state === 'working') ? s.model : null))
  const row = (value: string | null, text: string) => (
    <label key={value ?? ''} className="agent-option is-model">
      <input type="radio" name={`${id}-model`} checked={kept === value} onChange={() => void change({ [MODEL_FIELD[agent]]: value })} />
      <svg className="agent-option-check" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M3.5 8.5l3 3 6-7" />
      </svg>
      <span>{text}</span>
      {value === null && kept === null && using && (
        <span data-testid="model-now" className="agent-option-note">
          {using}
        </span>
      )}
    </label>
  )
  return (
    <fieldset>
      <legend>{m.agentWindow.model}</legend>
      {row(null, m.agentWindow.automatic)}
      {kept && !models.some((x) => x.id === kept) && row(kept, kept)}
      {models.map((x) => row(x.id, x.name))}
      {asking && !known && <Skeleton count={3} className="agent-models-wait" />}
    </fieldset>
  )
}
