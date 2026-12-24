// The Claude Code and Codex on this computer (`GET /api/chat/programs`), for the chat's line and its card: read when the
// chat opens and again with the choice. `null`: not known yet (the core checks each program whole, which takes a moment).
import { create } from 'zustand'
import type { ChatAgent } from '../../agents'
import { api } from '../../api'
import type { AgentProblem, AgentProgram, AgentSettings } from '../../chat'

type Programs = Partial<Record<ChatAgent, AgentProgram>>
export const usePrograms = create<{ programs: Programs | null }>(() => ({ programs: null }))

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
