// The agent window's content: two tabs that say where one talks to an agent (panels/agent/). "Chat here" is the user's
// own Claude Code (or Codex, or another ACP agent), run by OVS: its replies, the steps it takes and the questions it
// asks; sign-in; and a message box. Comments on the preview go along with the next message. "In your own app" is
// panels/agent/OwnApp.tsx.
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react'
import { api } from '../api'
import { plainError } from '../errors'
import { lacks, type Talk } from '../agents'
import { chosenName, isSubagent, stepsBySubagent, keyProvider, type AgentSettings, type AuthMethod, type ChatEntry, type ChatStatus } from '../chat'
import { t, useT, type Messages } from '../i18n'
import { useStudio } from '../store'
import { AgentLine } from './agent/AgentLine'
import { AgentProblem } from './agent/AgentProblem'
import { EditQuestion } from './agent/EditQuestion'
import { OwnApp } from './agent/OwnApp'
import { panelId, TalkTabs } from './agent/TalkTabs'
import { relativeWhen } from './ConversationList'
import { openComments } from './EditsPanel'
import { Markdown } from './Markdown'
import '../styles/agent.css'

/** The adapters' sign-in methods, named by what the person does (unknown ones keep the adapter's name). */
const METHOD_KEY: Record<string, keyof Messages['chat']['method']> = {
  'claude-ai-login': 'claude',
  'claude-login': 'claude',
  'console-login': 'console',
  'chat-gpt': 'chatGpt',
  'chat-gpt-device-code': 'deviceCode',
  'api-key': 'apiKey',
}
const methodLabel = (m: AuthMethod, msg: Messages) => {
  const k = METHOD_KEY[m.id]
  return k ? msg.chat.method[k] : m.name
}
const methodHint = (m: AuthMethod, msg: Messages) => {
  const k = METHOD_KEY[m.id]
  return k ? msg.chat.methodHint[k] : (m.description ?? undefined)
}
/** A step's title: OVS's own tools ("ovs: get_timeline", "mcp__ovs__add_track") in words; anything else as written. */
export function toolTitle(title: string, m: Messages): string {
  const name = /^(?:ovs: |mcp__ovs__)([a-z_]+)$/.exec(title)?.[1]
  if (name && Object.hasOwn(m.chat.ovsTool, name)) return m.chat.ovsTool[name as keyof Messages['chat']['ovsTool']]
  // Claude Code's own steps whose title is just the tool's name ("ToolSearch").
  if (Object.hasOwn(m.chat.agentTool, title)) return m.chat.agentTool[title as keyof Messages['chat']['agentTool']]
  return title
}
const lookup = (table: Record<string, string>, key: string) => (Object.hasOwn(table, key) ? table[key]! : key)

const toastError = (e: unknown) => useStudio.getState().showToast(plainError(e, t()))

/** The keychain account for the agent the chat runs (by its name), else for the configured one. */
function providerFor(agentName: string | null, settings: AgentSettings | null): 'anthropic' | 'openai' | null {
  if (agentName === 'Claude Code') return 'anthropic'
  if (agentName === 'Codex') return 'openai'
  return settings ? keyProvider(settings.agent) : 'anthropic'
}

/** How many of a subagent's steps show; the earlier ones fold away. */
const SHOWN_STEPS = 3

/** A subagent: its task, its state, and the steps it took (its own subagents nest inside). */
function SubagentCard({ e, steps, agent }: { e: ChatEntry; steps: Map<string, ChatEntry[]>; agent: string }) {
  const m = useT()
  // A subagent's call stays "pending" while it works: show it as working.
  const raw = e.tool?.status ?? 'pending'
  const status = raw === 'pending' ? 'in_progress' : raw
  const mine = steps.get(e.id) ?? []
  const earlier = mine.slice(0, Math.max(0, mine.length - SHOWN_STEPS))
  const recent = mine.slice(earlier.length)
  return (
    <div data-testid="chat-subagent" className={`subagent is-${status}`}>
      <div className="subagent-head">
        <span className="tool-dot" aria-hidden="true" />
        <span className="subagent-role">{m.chat.subagent}</span>
        <span className="subagent-title">{e.tool?.title}</span>
        <span className="tool-status">{lookup(m.chat.tool, status)}</span>
      </div>
      {earlier.length > 0 && (
        <details className="subagent-earlier">
          <summary>{m.chat.earlierSteps(earlier.length)}</summary>
          <div className="subagent-steps">
            {earlier.map((x) => (
              <Entry key={x.id} e={x} agent={agent} steps={steps} />
            ))}
          </div>
        </details>
      )}
      {recent.length > 0 && (
        <div className="subagent-steps">
          {recent.map((x) => (
            <Entry key={x.id} e={x} agent={agent} steps={steps} />
          ))}
        </div>
      )}
    </div>
  )
}

/** One tool the agent used. A step the turn left open when it ended (stopped, crashed) is over too. */
function ToolRow({ e }: { e: ChatEntry }) {
  const m = useT()
  const live = useStudio((s) => s.chat.status.state === 'working')
  const said = e.tool?.status ?? 'pending'
  const status = live || said === 'completed' || said === 'failed' ? said : 'stopped'
  return (
    <div data-testid="chat-tool" className={`tool-row is-${status}`}>
      <span className="tool-dot" aria-hidden="true" />
      <span className="tool-title">{toolTitle(e.tool?.title ?? '', m)}</span>
      <span className="tool-status">{lookup(m.chat.tool, status)}</span>
    </div>
  )
}

function Entry({ e, agent, steps }: { e: ChatEntry; agent: string; steps: Map<string, ChatEntry[]> }) {
  const m = useT()
  if (isSubagent(e)) return <SubagentCard e={e} steps={steps} agent={agent} />
  switch (e.role) {
    case 'user':
      return <div className="msg msg-you">{e.text}</div>
    case 'agent':
      return (
        <div className="msg msg-agent">
          <Markdown text={e.text} />
        </div>
      )
    case 'thought':
      return (
        <details className="msg-thought">
          <summary>{m.chat.thinking}</summary>
          {e.text}
        </details>
      )
    case 'notice':
      return <div className="msg-notice">{e.text}</div>
    case 'divider':
      return (
        <div className="chat-divider" role="separator">
          <span>{m.conversations.continued}</span>
        </div>
      )
    case 'tool':
      return <ToolRow e={e} />
    case 'permission': {
      const p = e.permission
      if (!p) return null
      const said = (o: { name: string; kind: string }) => lookup(m.chat.answer, o.kind) === o.kind ? o.name : lookup(m.chat.answer, o.kind)
      const chosen = p.options.find((o) => o.id === p.outcome)
      const answer = (optionId: string | null) => api.post('/api/chat/permission', { requestId: p.requestId, optionId }).catch(toastError)
      return (
        <div data-testid="chat-permission" className="ask">
          <p>{m.chat.wantsToRun(agent)}</p>
          <code className="ask-what">{p.title}</code>
          {p.outcome ? (
            <p className="ask-answered">{m.chat.youChose(chosen ? said(chosen) : m.chat.stopped)}</p>
          ) : (
            <div className="actions">
              {p.options.map((o) => (
                <button key={o.id} type="button" className={o.kind === 'allow_once' ? 'primary' : undefined} title={o.kind.endsWith('_always') ? m.chat.always : undefined} onClick={() => void answer(o.id)}>
                  {said(o)}
                </button>
              ))}
              {!p.options.some((o) => o.kind.startsWith('reject')) && (
                <button type="button" onClick={() => void answer(null)}>
                  {m.chat.dontAllow}
                </button>
              )}
            </div>
          )}
        </div>
      )
    }
  }
}

function SignIn({ settings }: { settings: AgentSettings | null }) {
  const status = useStudio((s) => s.chat.status)
  // On an API key the key is the one way in: its field is there at once, and there is nothing to sign in to.
  const ways = status.authMethods.filter((w) => w.kind.type !== 'apiKey')
  const byKey = ways.length === 0 && status.authMethods.length > 0
  const [keyWanted, setKeyOpen] = useState(false)
  const keyOpen = keyWanted || byKey
  const [key, setKey] = useState('')
  const [waiting, setWaiting] = useState(false)
  const m = useT()
  const agent = status.agent ?? m.chat.theAgentLower
  const provider = providerFor(status.agent, settings)
  const signIn = async (m: AuthMethod) => {
    try {
      await api.post('/api/chat/sign-in', { methodId: m.id })
      setWaiting(true)
    } catch (e) {
      toastError(e)
    }
  }
  const saveKey = async () => {
    if (!provider || !key.trim()) return
    try {
      await api.put(`/api/agent-keys/${provider}`, { key })
      setKey('')
      setKeyOpen(false)
      useStudio.getState().showToast(t().chat.keySaved(agent))
      await useStudio.getState().loadAgentSettings()
    } catch (e) {
      toastError(e)
    }
  }
  const [first, ...rest] = ways
  return (
    <section data-testid="chat-sign-in" className="sign-in" aria-labelledby="sign-in-title">
      <h2 id="sign-in-title">{m.chat.signInTitle(agent)}</h2>
      {!byKey && <p>{provider === 'openai' ? m.chat.signInCodex : m.chat.signInClaude}</p>}
      {waiting && <p className="sign-in-wait">{m.chat.finishInBrowser}</p>}
      {status.error && <p className="error-text">{status.error}</p>}
      {first && (
        <button type="button" className="primary wide" onClick={() => void signIn(first)} title={methodHint(first, m)}>
          {methodLabel(first, m)}
        </button>
      )}
      {rest.length > 0 && (
        <div className="actions">
          {rest.map((am) => (
            <button key={am.id} type="button" onClick={() => void signIn(am)} title={methodHint(am, m)}>
              {methodLabel(am, m)}
            </button>
          ))}
        </div>
      )}
      {provider && !keyOpen && (
        <button type="button" className="link" onClick={() => setKeyOpen(true)}>
          {m.chat.useKeyInstead}
        </button>
      )}
      {provider && keyOpen && (
        <form
          className="key-form"
          onSubmit={(ev) => {
            ev.preventDefault()
            void saveKey()
          }}
        >
          <label>
            {m.chat.apiKey}
            <input type="password" autoComplete="off" value={key} onChange={(ev) => setKey(ev.target.value)} />
          </label>
          <button type="submit" disabled={!key.trim()}>
            {m.chat.save}
          </button>
          <p className="hint">{provider === 'anthropic' && !byKey ? `${m.chat.keySwitchesBilling} ${m.chat.keyKept}` : m.chat.keyKept}</p>
        </form>
      )}
    </section>
  )
}

/** A message sent: the status and the transcript's length then, and the conversation it went to. */
type Sent = { text: string; status: ChatStatus; from: number; current: string | null }

export function ChatPanel() {
  const chat = useStudio((s) => s.chat)
  const open = openComments(useStudio((s) => s.comments))
  const settings = useStudio((s) => s.agentSettings)
  const { loadAgentSettings, saveAgentSettings } = useStudio.getState()
  const [text, setText] = useState('')
  const box = useRef<HTMLTextAreaElement>(null)
  const m = useT()
  // The tab is the user's, kept in the settings; a click shows it at once, before the core has written it down.
  const [picked, setPicked] = useState<Talk | null>(null)
  const talk: Talk = picked ?? settings?.talk ?? 'here'
  const [read, setRead] = useState(settings !== null)
  useEffect(() => {
    let live = true
    void loadAgentSettings()
      .catch(() => undefined)
      .finally(() => live && setRead(true))
    return () => {
      live = false
    }
  }, [loadAgentSettings])

  // A request handed over (the model library's Ask the agent), once: here the message box gets it, under anything typed
  // and not sent yet; for the agent's own app it is shown to copy. It follows the user to the other tab.
  const draft = useStudio((s) => s.agentDraft)
  const asked = useRef<string | null>(null)
  const type = (request: string) => {
    asked.current = request
    setText((t) => (t.trim() ? `${t}\n${request}` : request))
  }
  useEffect(() => {
    if (draft == null || !read) return
    useStudio.setState({ agentDraft: null })
    if (talk === 'ownApp') {
      useStudio.setState({ handedRequest: draft })
      return
    }
    type(draft)
    box.current?.focus()
  }, [draft, read, talk])
  const goTo = (to: Talk) => {
    if (to === talk) return
    setPicked(to)
    const handed = useStudio.getState().handedRequest
    if (to === 'here' && handed) {
      useStudio.setState({ handedRequest: null })
      type(handed)
    } else if (to === 'ownApp' && asked.current && text.endsWith(asked.current)) {
      useStudio.setState({ handedRequest: asked.current })
      setText(text.slice(0, -asked.current.length).trimEnd())
      asked.current = null
    }
    void saveAgentSettings({ talk: to })
  }

  // The log follows the newest words while the reader is at its end: a new line, and the agent's answer growing as it
  // streams into the same line. A reader who scrolled up to read stays where they are until they come back down.
  const log = useRef<HTMLDivElement>(null)
  const following = useRef(true)
  const onLogScroll = () => {
    const el = log.current
    if (el) following.current = el.scrollHeight - el.scrollTop - el.clientHeight < 32
  }
  const newest = chat.entries.at(-1)
  const grew = `${chat.entries.length}|${newest?.text.length ?? 0}|${newest?.tool?.status ?? ''}|${newest?.permission?.outcome ?? ''}`
  useLayoutEffect(() => {
    const el = log.current
    if (el && following.current) el.scrollTop = el.scrollHeight
  }, [grew, talk, chat.status.state])

  const { status } = chat
  const steps = stepsBySubagent(chat.entries)
  // A conversation handed over from the welcome screen: what came before the divider starts folded (spec goal 5).
  const current = useStudio((s) => s.conversations.current)
  const [unfolded, setUnfolded] = useState(false)
  useEffect(() => setUnfolded(false), [current])
  const top = chat.entries.filter((e) => !e.parent || !steps.has(e.parent))
  const cut = top.map((e) => e.role).lastIndexOf('divider')
  const folded = cut > 0 && !unfolded ? top.slice(0, cut) : []
  const shown = folded.length > 0 ? top.slice(cut) : top
  const foldedTalk = folded.filter((e) => e.role === 'user' || e.role === 'agent').length
  const foldedWhen = relativeWhen(folded.at(-1)?.at ?? '', new Date(), m)
  // Subagents still at work in this turn (a turn that ended leaves none working).
  const working = status.state === 'working' ? chat.entries.filter((e) => isSubagent(e) && (e.tool?.status === 'in_progress' || e.tool?.status === 'pending')).length : 0
  const agent = chosenName(settings, status.agent, m.chat.theAgentLower)

  // Messages sent that the agent has not begun (one it began stands in the chat). When the agent fails, the core drops them:
  // they go back into the box, above what was typed meanwhile, so "send it again" is one key.
  const waiting = useRef<Sent[]>([])
  const began = (w: Sent) => useStudio.getState().chat.entries.slice(w.from).some((e) => e.role === 'user' && e.text === w.text)
  useEffect(() => {
    waiting.current = waiting.current.filter((w) => (w.current === null || w.current === current) && !began(w))
    if (status.state !== 'error') return
    const back = waiting.current.filter((w) => w.status !== status).map((w) => w.text)
    if (back.length === 0) return
    waiting.current = []
    setText((typed) => (back.includes(typed.trim()) ? back.join('\n') : [...back, typed].filter((l) => l.trim()).join('\n')))
  }, [chat, current])
  const send = async () => {
    const t = text.trim()
    if (!t) return
    const mine = { text: t, status, from: chat.entries.length, current }
    waiting.current.push(mine)
    try {
      await api.post('/api/chat/prompt', { text: t })
      // Given back already (the agent failed before this answer came): it stays.
      if (waiting.current.includes(mine) || began(mine)) setText('')
      asked.current = null
    } catch (e) {
      waiting.current = waiting.current.filter((w) => w !== mine)
      toastError(e)
    }
  }
  const onKey = (ev: KeyboardEvent<HTMLTextAreaElement>) => {
    if (ev.key === 'Enter' && !ev.shiftKey) {
      ev.preventDefault()
      void send()
    }
  }

  return (
    <div className={`chat is-${status.state}`}>
      <TalkTabs talk={talk} onChange={goTo} />
      <EditQuestion />
      {talk === 'ownApp' ? (
        <div role="tabpanel" id={panelId} aria-labelledby="agent-talk-ownApp" className="talk-panel">
          <OwnApp />
        </div>
      ) : (
        <div role="tabpanel" id={panelId} aria-labelledby="agent-talk-here" className="talk-panel">
          {settings && <AgentLine settings={settings} onChange={saveAgentSettings} />}
          <div ref={log} className="chat-log scroll-area" aria-live="polite" onScroll={onLogScroll}>
            {chat.entries.length === 0 && status.state !== 'needsSignIn' && !status.problem && !(settings && lacks(settings)) && (
              <p className="chat-empty">
                {status.state === 'starting' ? m.chat.starting(agent) : m.chat.emptyHint(agent)}
              </p>
            )}
            {folded.length > 0 && (
              <button type="button" className="chat-fold" onClick={() => setUnfolded(true)}>
                {m.conversations.earlier(foldedTalk, foldedWhen)}
              </button>
            )}
            {shown.map((e) => (
              <Entry key={e.id} e={e} agent={agent} steps={steps} />
            ))}
            {status.state === 'needsSignIn' && <SignIn settings={settings} />}
            {status.problem && <AgentProblem problem={status.problem} agent={agent} />}
            {status.state === 'error' && !status.problem && (
              <div data-testid="chat-error" className="stopped">
                <p className="error-text">{status.error ?? m.chat.agentStopped(agent)}</p>
                <p className="hint">{m.chat.restartHint(agent)}</p>
              </div>
            )}
            {/* What a new line scrolls into view; it takes back the gap before it, so the log's end keeps only its
                padding (DESIGN.md §4: the same space at both ends). */}
            <div className="chat-end" />
          </div>
          <div className="composer">
            {/* One round button in the box's corner: an up arrow sends; while the agent works and nothing is typed,
                it stops the agent instead (a message typed meanwhile waits its turn, so then it sends). */}
            <div className="composer-box">
              <textarea
                ref={box}
                data-testid="chat-input"
                rows={3}
                aria-label={m.chat.message(agent)}
                placeholder={m.chat.message(agent)}
                value={text}
                onChange={(ev) => setText(ev.target.value)}
                onKeyDown={onKey}
              />
              {status.state === 'working' && !text.trim() ? (
                <button type="button" className="composer-send is-stop" aria-label={m.chat.stop} title={m.chat.stop} onClick={() => void api.post('/api/chat/cancel', {}).catch(toastError)}>
                  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
                    <rect x="4" y="4" width="8" height="8" rx="1.5" fill="currentColor" />
                  </svg>
                </button>
              ) : (
                <button type="button" className="composer-send" aria-label={m.chat.send} title={m.chat.send} onClick={() => void send()} disabled={!text.trim()}>
                  <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
                    <path d="M8 13V3.5M3.5 8 8 3.5 12.5 8" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
                  </svg>
                </button>
              )}
            </div>
            <div className="composer-foot">
              <span className="composer-info">
                {open > 0 && (
                  <span data-testid="chat-comments">{m.chat.commentsIncluded(open)}</span>
                )}
                {status.queued > 0 && (
                  <span data-testid="chat-queued">{m.chat.waiting(status.queued)}</span>
                )}
                {working > 0 && <span data-testid="chat-subagents">{m.chat.subagentsWorking(working)}</span>}
              </span>
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
