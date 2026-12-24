// The model of the agent here and how much it thinks: Automatic (the person's own settings for the program), or one the
// program says the account can use. Asked when the settings open: the program is started for the answer. The last answer
// stands meanwhile.
import { useEffect, useState } from 'react'
import { api } from '../../api'
import { EFFORT_FIELD, MODEL_FIELD, type AgentModel, type AgentSettings } from '../../chat'
import { useT } from '../../i18n'
import { useStudio } from '../../store'
import type { Change } from './AgentOptions'
import { keepModels, usePrograms } from './programs'

export function ModelChoice({ agent, name, settings, change }: { agent: keyof typeof MODEL_FIELD; name: string; settings: AgentSettings; change: Change }) {
  const m = useT()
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
  const effort = settings[EFFORT_FIELD[agent]] ?? null
  // The one in use, of this agent and not of the one before.
  const using = useStudio(({ chat: { status: s } }) => (s.agent === name && (s.state === 'ready' || s.state === 'working') ? s.model : null))
  /** What a model can be told; `null`: not known. */
  const effortsOf = (id: string | null) => models.find((x) => (id ? x.id === id : x.usual))?.efforts ?? null
  const efforts = effortsOf(kept) ?? (effort ? [effort] : [])
  const words: Record<string, string> = m.agentWindow.efforts
  const oldest = models.findIndex((x) => x.older)

  const pickModel = (id: string | null) => {
    const can = effortsOf(id)
    // One that does not know the effort picked goes back to its own.
    const drop = effort && can && !can.includes(effort)
    void change({ [MODEL_FIELD[agent]]: id, ...(drop && { [EFFORT_FIELD[agent]]: null }) })
  }
  return (
    <>
      <label className="agent-row">
        <span>{m.agentWindow.model}</span>
        <select value={kept ?? ''} aria-busy={asking && !known} onChange={(e) => pickModel(e.target.value || null)}>
          <option value="">{kept === null && using ? `${m.agentWindow.automatic} (${using})` : m.agentWindow.automatic}</option>
          {kept && !models.some((x) => x.id === kept) && <option value={kept}>{kept}</option>}
          {models.map((x, i) => (
            <option key={x.id} value={x.id} className={i > 0 && i === oldest ? 'is-apart' : undefined}>
              {x.name}
            </option>
          ))}
        </select>
      </label>
      {efforts.length > 0 && (
        <label className="agent-row">
          <span>{m.agentWindow.effort}</span>
          <select value={effort ?? ''} onChange={(e) => void change({ [EFFORT_FIELD[agent]]: e.target.value || null })}>
            <option value="">{m.agentWindow.automatic}</option>
            {effort && !efforts.includes(effort) && <option value={effort}>{words[effort] ?? own(effort)}</option>}
            {efforts.map((x) => (
              <option key={x} value={x}>
                {words[x] ?? own(x)}
              </option>
            ))}
          </select>
        </label>
      )}
    </>
  )
}

/** A word of the program's that OVS has none for: as the program writes it, with a capital. */
const own = (word: string) => word.charAt(0).toUpperCase() + word.slice(1)
