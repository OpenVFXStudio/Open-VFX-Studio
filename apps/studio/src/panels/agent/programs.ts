// The Claude Code, Codex and Antigravity on this computer (`GET /api/chat/programs`), for the chat's line and its card: read when the
// chat opens and again with its settings. `null`: not known yet (the core checks each program whole, which takes a moment).
import { create } from 'zustand'
import type { ChatAgent } from '../../agents'
import { api } from '../../api'
import { readKept, writeKept } from '../../kept'
import { MODEL_FIELD, type AgentModel, type AgentProblem, type AgentProgram, type AgentSettings } from '../../chat'

type Programs = Partial<Record<ChatAgent, AgentProgram>>
/** The models each program last said the account can use (ModelChoice.tsx asks). Kept, so that the one picked has its name
 *  when the app opens again, without starting a program for it. */
type Models = Partial<Record<ChatAgent, AgentModel[]>>
const MODELS_KEY = 'ovs.agentModels'
function modelsKept(): Models {
  try {
    const all = Object.entries(JSON.parse(readKept(MODELS_KEY) ?? '{}') as Record<string, unknown>)
    return Object.fromEntries(all.filter(([, l]) => Array.isArray(l) && l.every((x) => typeof x?.id === 'string' && typeof x?.name === 'string')))
  } catch {
    return {}
  }
}
export const usePrograms = create<{ programs: Programs | null; models: Models }>(() => ({ programs: null, models: modelsKept() }))
export function keepModels(agent: ChatAgent, list: AgentModel[]): void {
  const models = { ...usePrograms.getState().models, [agent]: list }
  usePrograms.setState({ models })
  writeKept(MODELS_KEY, JSON.stringify(models))
}
/** As when the app opens (tests). */
export const readModelsAgain = () => usePrograms.setState({ models: modelsKept() })

let asked = 0
export function readPrograms(): void {
  const mine = ++asked
  void api
    .get<Programs>('/api/chat/programs')
    // Not to be had: nothing is known to be wrong, and the first message says what is.
    .catch((): Programs => usePrograms.getState().programs ?? {})
    .then((programs) => mine === asked && usePrograms.setState({ programs }))
}

/** What keeps this agent's program from starting, as far as is known. */
export function wrongWith(programs: Programs | null, agent: ChatAgent): AgentProblem | null {
  const p = programs?.[agent]
  return p && p.state !== 'ready' && agent !== 'custom' ? { kind: p.state, reason: p.reason, agent, installUrl: p.installUrl } : null
}

/** Whether the person has yet to sign in to this agent, as far as is known. By key, the program's own sign-in does not count. */
export const signedOut = (programs: Programs | null, s: AgentSettings): boolean =>
  s.agent !== 'custom' && !(s.agent === 'claude' && s.claudeAuth === 'apiKey') && programs?.[s.agent]?.state === 'ready' && programs[s.agent]!.signIn === 'signedOut'

/** The model picked in OVS for this agent, else the recommended one. Its name is known once the program was asked; the
 *  recommended one is not known before that (`null`), nor with an OpenAI key, where Codex keeps to its own settings. */
export function keptModel(s: AgentSettings, models: Models): { id: string; name: string } | null {
  if (s.agent === 'custom') return null
  const id = s[MODEL_FIELD[s.agent]]
  if (id) return { id, name: models[s.agent]?.find((x) => x.id === id)?.name ?? id }
  const best = s.agent === 'codex' && s.keys.openai ? undefined : models[s.agent]?.find((x) => x.recommended)
  return best ? { id: best.id, name: best.name } : null
}
