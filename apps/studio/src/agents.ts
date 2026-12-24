// Who the agents are, in the words the studio uses: where one talks to them (the two tabs of the agent window), which of
// them OVS offers for the chat, what a connected one calls itself, and what an agent in its own app has done here.
// No import of './i18n' (index) here: the store imports this file.
import type { AgentChoice, AgentSettings, Chat } from './chat'
import type { AgentWork, History } from './store'
import type { Messages } from './i18n/en'

/** Where the user talks to an agent: here, or in the agent's own app. Kept in the settings; not a lock on editing. */
export type Talk = 'here' | 'ownApp'

/** A connected agent. `inApp`: the tools of the chat here, not an agent in its own app. */
export type ConnectedAgent = { id: string; client: string; connectedAt: string; inApp?: boolean }
export const inOwnApp = (a: ConnectedAgent): boolean => !a.inApp

export type ChatAgent = AgentChoice
/** The agents offered for the chat here: only what has been tried for real. */
export const CHAT_AGENTS: readonly ChatAgent[] = ['claude', 'codex', 'antigravity', 'custom']

/** Whether a request made elsewhere in OVS (a New effect button, the model library) goes to an agent in its own app: the
 *  user talks to one there, or one is connected from there and the agent here has not started. */
export const asksOwnApp = (s: { agentSettings: AgentSettings | null; agents: ConnectedAgent[]; chat: Chat }): boolean =>
  s.agentSettings?.talk === 'ownApp' || (s.agents.some(inOwnApp) && !['starting', 'ready', 'working'].includes(s.chat.status.state))

/** What a chat with these settings still lacks before a message can start it. */
export function lacks(s: AgentSettings): 'key' | 'command' | null {
  if (s.agent === 'claude' && s.claudeAuth === 'apiKey' && !s.keys?.anthropic) return 'key'
  if (s.agent === 'custom' && !s.customCommand?.trim()) return 'command'
  return null
}

/** Who pays, in a few words (nothing for another agent: that is between the user and it). */
export function pays(s: AgentSettings, m: Messages): string | null {
  const p = m.agentWindow.pays
  if (s.agent === 'claude') return s.claudeAuth === 'apiKey' ? p.key : p.plan
  if (s.agent === 'codex') return s.keys?.openai ? p.codexKey : p.codexPlan
  if (s.agent === 'antigravity') return p.google
  return null
}

/** The rows of "In your own app". A client OVS has no row for goes under its own name. */
export type OwnApp = 'claude' | 'codex' | 'other'
export const appOf = (client: string): OwnApp => (/^claude[-_ ]?code/i.test(client) ? 'claude' : /^codex/i.test(client) ? 'codex' : 'other')

const NAMES: [RegExp, string][] = [
  [/^claude[-_ ]?code/i, 'Claude Code'],
  [/^claude/i, 'Claude'],
  [/^codex/i, 'Codex'],
  [/^antigravity/i, 'Antigravity'],
  [/^gemini/i, 'Gemini CLI'],
  [/^cursor/i, 'Cursor'],
  [/^opencode/i, 'OpenCode'],
  [/^windsurf/i, 'Windsurf'],
  [/^(visual studio code|vscode)/i, 'VS Code'],
]
/** The name people know an agent by, from what its program calls itself ("claude-code"); any other name as it is. */
export const clientName = (client: string): string => NAMES.find(([re]) => re.test(client))?.[1] ?? client
/** An agent as the person reads it, wherever it is named: `agent` is the one that did not say what it is. */
export const agentName = (name: string, m: Messages): string => (name === 'agent' ? m.chat.agent : clientName(name))

/** Another app's own agents, one entry for each name, with how many sessions it has. */
export function otherApps(agents: ConnectedAgent[]): { name: string; sessions: number }[] {
  const by = new Map<string, number>()
  for (const a of agents) {
    if (!inOwnApp(a) || appOf(a.client) !== 'other') continue
    const name = clientName(a.client)
    by.set(name, (by.get(name) ?? 0) + 1)
  }
  return [...by].map(([name, sessions]) => ({ name, sessions }))
}

/** The open runs of agents in their own apps. One that did not say where it is counts while the chat here is quiet. */
export const ownAppRuns = (work: AgentWork, chatWorking = false) => work.editing.filter((e) => e.side === 'external' || (!e.side && !chatWorking))

/** The last runs agents in their own apps finished here, newest first. */
export const lastOwnAppRuns = (history: History, n: number) =>
  history.runs
    .filter((r) => r.side === 'external' && r.endedAt)
    .sort((a, b) => (a.endedAt! < b.endedAt! ? 1 : -1))
    .slice(0, n)
