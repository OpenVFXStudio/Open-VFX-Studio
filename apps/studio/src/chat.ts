// No import of './i18n' (index) here: the store imports this file, and i18n imports the store. Callers pass the
// dictionary in.
import type { Messages } from './i18n/en'

// The in-app agent chat as the core reports it (`GET /api/chat`, WS `chat` events): the user's own agent, run by
// the core over ACP. Entries are upserted by id, so a streaming reply replaces its entry as it grows.

export type ChatState = 'idle' | 'starting' | 'needsSignIn' | 'ready' | 'working' | 'error'

export type AuthKind = { type: 'agent' } | { type: 'terminal'; command: string; args: string[] } | { type: 'apiKey'; provider: string }
export type AuthMethod = { id: string; name: string; description: string | null; kind: AuthKind }

export type ChatStatus = {
  state: ChatState
  agent: string | null
  authMethods: AuthMethod[]
  error: string | null
  queued: number
}

/** `divider`: where a welcome-screen conversation was handed to the project's. */
export type EntryRole = 'user' | 'agent' | 'thought' | 'tool' | 'permission' | 'notice' | 'divider'
/** `name`: the tool's own name when the agent gives it; `Agent` / `Task` is a subagent. */
export type ToolInfo = { title: string; kind: string | null; status: string; name?: string | null }
export type PermOption = { id: string; name: string; kind: string }
export type PermissionInfo = { requestId: string; title: string; options: PermOption[]; outcome: string | null }
/** `parent`: for a step a subagent took, the entry id of that subagent's tool call. */
export type ChatEntry = { id: string; role: EntryRole; text: string; tool: ToolInfo | null; permission: PermissionInfo | null; parent?: string | null; at: string }

/** A tool call that started a subagent (Claude Code's Agent tool, formerly Task). */
export const isSubagent = (e: ChatEntry): boolean => e.role === 'tool' && (e.tool?.name === 'Agent' || e.tool?.name === 'Task')

/** Entries a subagent made, by the id of that subagent's entry. Entries whose parent is not in the list stay top level. */
export function stepsBySubagent(entries: ChatEntry[]): Map<string, ChatEntry[]> {
  const ids = new Set(entries.map((e) => e.id))
  const out = new Map<string, ChatEntry[]>()
  for (const e of entries) {
    if (!e.parent || !ids.has(e.parent)) continue
    const list = out.get(e.parent) ?? []
    list.push(e)
    out.set(e.parent, list)
  }
  return out
}

export type Chat = { status: ChatStatus; entries: ChatEntry[] }

/** Who edits the project, one at a time: Claude in OVS, or the Claude Code desktop app (an agent outside OVS). */
export type Owner = 'none' | 'inApp' | 'external'
export type Control = { owner: Owner; request: { client: string; at: string } | null }
export type ControlEvent = { type: 'control' } & Control
export const NO_CONTROL: Control = { owner: 'none', request: null }
export type ChatEvent = { type: 'chat'; status?: ChatStatus; entry?: ChatEntry }

/** One of the open project's (or the welcome screen's) conversations. `agent`: the setting it was held with. */
export type ConversationMeta = { id: string; title: string; createdAt: string; updatedAt: string; agent: string | null; entries: number }
/** The list, newest used first, and the open one (`null`: a new one, not saved yet). */
export type Conversations = { current: string | null; conversations: ConversationMeta[] }
export type ConversationsEvent = { type: 'chat_conversations' } & Conversations
export const NO_CONVERSATIONS: Conversations = { current: null, conversations: [] }

export const EMPTY_CHAT: Chat = { status: { state: 'idle', agent: null, authMethods: [], error: null, queued: 0 }, entries: [] }

/** Applies one `chat` event: the new status, and/or the entry added or replaced by id (order of first arrival). */
export function applyChat(chat: Chat, ev: ChatEvent): Chat {
  let entries = chat.entries
  if (ev.entry) {
    const e = ev.entry
    const i = entries.findIndex((x) => x.id === e.id)
    entries = i >= 0 ? entries.map((x, k) => (k === i ? e : x)) : [...entries, e]
  }
  return { status: ev.status ?? chat.status, entries }
}

export type AgentChoice = 'claude' | 'codex' | 'custom' | 'external'
/** How the in-app Claude Code is paid for: the user's Claude plan, or an Anthropic API key (pay per use). */
export type ClaudeAuth = 'plan' | 'apiKey'
export type AgentSettings = {
  agent: AgentChoice
  customCommand: string | null
  autoApproveOvsTools: boolean
  claudeAuth: ClaudeAuth
  keys: { anthropic: boolean; openai: boolean }
}

/** The picker's choices: which agent, and for Claude Code how it is paid for, as one decision. */
export type PickerChoice = 'claude-plan' | 'claude-key' | 'codex' | 'custom' | 'external' | 'mcp'
/** Labels: `messages.chat.picker[id]`. */
export const PICKER: { id: PickerChoice; patch: Partial<AgentSettings> }[] = [
  { id: 'claude-plan', patch: { agent: 'claude', claudeAuth: 'plan' } },
  { id: 'claude-key', patch: { agent: 'claude', claudeAuth: 'apiKey' } },
  { id: 'codex', patch: { agent: 'codex' } },
  { id: 'custom', patch: { agent: 'custom' } },
  { id: 'external', patch: { agent: 'external' } },
  // Another agent over OVS's MCP server: the same outside-agent mode as the desktop app, under its own name.
  { id: 'mcp', patch: { agent: 'external' } },
]
/** What the picker offers: what OVS has been tried with, and any other agent over MCP. A choice saved before (the API
 *  key, Codex, a custom command) is still shown while it is the current one. */
export const OFFERED: PickerChoice[] = ['claude-plan', 'external', 'mcp']
/** Which of the two outside-agent choices was picked last (both save `agent: external`). */
export const OUTSIDE_KEY = 'ovs.outsideAgent'

export const pickerChoice = (s: AgentSettings, outside: 'external' | 'mcp' = 'external'): PickerChoice =>
  s.agent === 'claude' ? (s.claudeAuth === 'apiKey' ? 'claude-key' : 'claude-plan') : s.agent === 'external' ? outside : s.agent

/** One line under the picker: who pays, and how (none for the desktop app: OVS runs nothing there to pay for). */
export function billingLine(s: AgentSettings, m: Messages): string | null {
  const b = m.chat.billing
  switch (pickerChoice(s)) {
    case 'claude-plan':
      return b.plan
    case 'claude-key':
      return s.keys.anthropic ? b.key : `${b.key} ${b.noKeyYet}`
    case 'codex':
      return s.keys.openai ? b.codexKey : b.codexPlan
    case 'custom':
      return b.custom
    case 'external':
    case 'mcp':
      return null
  }
}

/** The agent's display name for a choice (before the core reports the running one). */
export const agentName = (s: AgentSettings | null, m: Messages): string => (s?.agent === 'codex' ? 'Codex' : s?.agent === 'custom' ? m.chat.theAgent : 'Claude Code')

/** The keychain account whose key the agent uses (`null`: none). */
export const keyProvider = (agent: AgentChoice): 'anthropic' | 'openai' | null => (agent === 'claude' ? 'anthropic' : agent === 'codex' ? 'openai' : null)
