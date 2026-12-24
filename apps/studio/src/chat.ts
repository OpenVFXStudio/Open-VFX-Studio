// No import of './i18n' (index) here: the store imports this file, and i18n imports the store. Callers pass the
// dictionary in.
import type { Messages } from './i18n/en'

// The in-app agent chat as the core reports it (`GET /api/chat`, WS `chat` events): the user's own agent, run by
// the core over ACP. Entries are upserted by id, so a streaming reply replaces its entry as it grows.

export type ChatState = 'idle' | 'starting' | 'needsSignIn' | 'ready' | 'working' | 'error'

export type AuthKind = { type: 'agent' } | { type: 'terminal'; command: string; args: string[] } | { type: 'apiKey'; provider: string }
export type AuthMethod = { id: string; name: string; description: string | null; kind: AuthKind }

/** Why the agent's own program was not started: not on this computer, not confirmed as its maker's, or too old. */
export type AgentProblem = {
  kind: 'missing' | 'refused' | 'tooOld'
  reason?: 'unsigned' | 'wrongMaker' | 'cannotCheck' | 'notAProgram' | null
  /** The file that was refused. */
  path?: string | null
  agent: ProgramAgent
  installUrl: string
}

/** An agent's program on this computer (`GET /api/chat/programs`). */
export type AgentProgram = {
  state: 'ready' | AgentProblem['kind']
  reason: AgentProblem['reason']
  version: string | null
  source: 'installed' | 'desktopApp' | null
  signIn: 'signedIn' | 'signedOut' | 'unknown'
  pays: 'plan' | 'key' | 'other' | null
  installUrl: string
}

export type ChatStatus = {
  state: ChatState
  agent: string | null
  authMethods: AuthMethod[]
  error: string | null
  problem?: AgentProblem | null
  /** The model in use, as the program calls it. */
  model?: string | null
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

/** Which side has the project: the agent in OVS, or one in its own app. `request`: that one asks to edit while the agent in
 *  OVS works. */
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

export type AgentChoice = 'claude' | 'codex' | 'antigravity' | 'custom'
/** The ones OVS knows by name: it runs the program their maker has out. */
export type ProgramAgent = Exclude<AgentChoice, 'custom'>
export const PROGRAM_NAME: Record<ProgramAgent, string> = { claude: 'Claude Code', codex: 'Codex', antigravity: 'Antigravity' }
export const isProgramName = (name: string): boolean => Object.values(PROGRAM_NAME).includes(name)
/** How the in-app Claude Code is paid for: the user's Claude plan, or an Anthropic API key (pay per use). */
export type ClaudeAuth = 'plan' | 'apiKey'
/** A model the agent's program says this account can use (`GET /api/chat/models`). `id` is what is kept, `model` its whole
 *  name. `efforts`: how much it can be told to think, in the program's words; `effort`: how much it does without a
 *  choice; `recommended`: the one that answers without a choice; `older`: the program lists it apart. A list kept by an older
 *  OVS has none of them. */
export type AgentModel = { id: string; name: string; model: string; efforts?: string[]; effort?: string | null; recommended?: boolean; older?: boolean }
export type AgentSettings = {
  agent: AgentChoice
  /** Where the user talks to an agent: the tab of the agent window. */
  talk: 'here' | 'ownApp'
  customCommand: string | null
  autoApproveOvsTools: boolean
  claudeAuth: ClaudeAuth
  /** The model picked for each; `null`: the recommended one, the best the account can use. */
  claudeModel?: string | null
  codexModel?: string | null
  antigravityModel?: string | null
  /** How much each is to think, one of the model's `efforts`; `null`: as recommended, high. */
  claudeEffort?: string | null
  codexEffort?: string | null
  antigravityEffort?: string | null
  keys: { anthropic: boolean; openai: boolean }
}

/** Where the model picked for each agent is kept. */
export const MODEL_FIELD = { claude: 'claudeModel', codex: 'codexModel', antigravity: 'antigravityModel' } as const
export const EFFORT_FIELD = { claude: 'claudeEffort', codex: 'codexEffort', antigravity: 'antigravityEffort' } as const
/** Whether every message is billed to a key of the person's. */
export const byApiKey = (s: AgentSettings): boolean => (s.agent === 'claude' ? s.claudeAuth === 'apiKey' : s.agent === 'codex' && s.keys?.openai)

/** The name to show for the agent chosen. The status keeps the last one that ran (`ran`) until the next starts, so it
 *  counts only for another agent, and only when it is not one of ours. */
export const chosenName = (s: AgentSettings | null, ran: string | null | undefined, other: string): string =>
  s?.agent !== 'custom' ? PROGRAM_NAME[s?.agent ?? 'claude'] : s.customCommand && ran && !isProgramName(ran) ? ran : other

/** The keychain account whose key the agent uses (`null`: none). */
export const keyProvider = (agent: AgentChoice): 'anthropic' | 'openai' | null => (agent === 'claude' ? 'anthropic' : agent === 'codex' ? 'openai' : null)
