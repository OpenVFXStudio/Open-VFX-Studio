// The model of the agent here: Automatic (the person's own setting for the program), or one the program says the account
// can use. It is there only while the choice is open, and asks then: the program is started for the answer.
import { useEffect, useId, useState } from 'react'
import { api } from '../../api'
import type { AgentModel, AgentSettings } from '../../chat'
import { useT } from '../../i18n'
import { useStudio } from '../../store'
import { usePrograms } from './programs'

const FIELD = { claude: 'claudeModel', codex: 'codexModel' } as const

export function ModelChoice({ agent, name, settings, change }: { agent: keyof typeof FIELD; name: string; settings: AgentSettings; change: (patch: Partial<AgentSettings>) => Promise<void> }) {
  const m = useT()
  const id = useId()
  const [models, setModels] = useState<AgentModel[]>([])
  const here = usePrograms((s) => s.programs?.[agent]?.state === 'ready')
  // Who pays may change what there is.
  const byKey = agent === 'claude' ? settings.claudeAuth === 'apiKey' && settings.keys.anthropic : settings.keys.openai
  const plan = agent === 'claude' && settings.claudeAuth === 'plan'
  useEffect(() => {
    if (!here) return
    let gone = false
    void api
      .get<{ models?: AgentModel[] }>(`/api/chat/models?agent=${agent}`)
      .then((r) => gone || setModels(r.models ?? []))
      // Not to be had: Automatic and the one kept are still there.
      .catch(() => {})
    return () => {
      gone = true
    }
  }, [agent, here, byKey, plan])

  const kept = settings[FIELD[agent]] ?? null
  // The one in use, of this agent and not of the one before.
  const using = useStudio(({ chat: { status: s } }) => (s.agent === name && (s.state === 'ready' || s.state === 'working') ? (s.model ?? null) : null))
  const inUse = !kept && using ? (models.find((x) => x.id === using || x.model === using)?.name ?? using) : null
  return (
    <div className="agent-model">
      <label htmlFor={id}>{m.agentWindow.model}</label>
      <select id={id} value={kept ?? ''} onChange={(e) => void change({ [FIELD[agent]]: e.target.value || null })}>
        <option value="">{inUse ? m.agentWindow.automaticNow(inUse) : m.agentWindow.automatic}</option>
        {kept && !models.some((x) => x.id === kept) && <option value={kept}>{kept}</option>}
        {models.map((x) => (
          <option key={x.id} value={x.id}>
            {x.name}
          </option>
        ))}
      </select>
    </div>
  )
}
