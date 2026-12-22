// The Agent tab: your own Claude Code (or Codex, or another ACP agent), run by OVS and shown here. Its replies, the
// steps it takes and the questions it asks; sign-in; and a message box. Comments on the preview go along with your
// next message.
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react'
import { api } from '../api'
import { plainError } from '../errors'
import { agentName, billingLine, isSubagent, stepsBySubagent, keyProvider, OFFERED, OUTSIDE_KEY, PICKER, pickerChoice, type AgentSettings, type PickerChoice, type AuthMethod, type ChatEntry } from '../chat'
import { t, useT, type Messages } from '../i18n'
import { HUMAN, useStudio } from '../store'
import { relativeWhen } from './ConversationList'
import { openComments } from './EditsPanel'
import { Markdown } from './Markdown'
import { Skeleton } from '../ui/Skeleton'
import { Reason } from '../ui/Reason'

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
    case 'tool': {
      const status = e.tool?.status ?? 'pending'
      return (
        <div data-testid="chat-tool" className={`tool-row is-${status}`}>
          <span className="tool-dot" aria-hidden="true" />
          <span className="tool-title">{toolTitle(e.tool?.title ?? '', m)}</span>
          <span className="tool-status">{lookup(m.chat.tool, status)}</span>
        </div>
      )
    }
    case 'permission': {
      const p = e.permission
      if (!p) return null
      const answer = (optionId: string | null) => api.post('/api/chat/permission', { requestId: p.requestId, optionId }).catch(toastError)
      return (
        <div data-testid="chat-permission" className="ask">
          <p>{m.chat.wantsToRun(agent)}</p>
          <code className="ask-what">{p.title}</code>
          {p.outcome ? (
            <p className="ask-answered">{m.chat.youChose(p.options.find((o) => o.id === p.outcome)?.name ?? m.chat.stopped)}</p>
          ) : (
            <div className="actions">
              {p.options.map((o) => (
                <button key={o.id} type="button" className={o.kind === 'allow_once' ? 'primary' : undefined} onClick={() => void answer(o.id)}>
                  {o.name}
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
  const [keyOpen, setKeyOpen] = useState(false)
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
    } catch (e) {
      toastError(e)
    }
  }
  const [first, ...rest] = status.authMethods
  return (
    <section data-testid="chat-sign-in" className="sign-in" aria-labelledby="sign-in-title">
      <h2 id="sign-in-title">{m.chat.signInTitle(agent)}</h2>
      <p>{provider === 'openai' ? m.chat.signInCodex : m.chat.signInClaude(agent)}</p>
      {waiting && <p className="sign-in-wait">{m.chat.finishInBrowser}</p>}
      {status.error && <p className="error-text">{status.error}</p>}
      {first && (
        <button type="button" className="primary wide" onClick={() => void signIn(first)} title={first.description ?? undefined}>
          {methodLabel(first, m)}
        </button>
      )}
      {rest.length > 0 && (
        <div className="actions">
          {rest.map((am) => (
            <button key={am.id} type="button" onClick={() => void signIn(am)} title={am.description ?? undefined}>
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
          <p className="hint">{provider === 'anthropic' ? `${m.chat.keySwitchesBilling} ${m.chat.keyKept}` : m.chat.keyKept}</p>
        </form>
      )}
    </section>
  )
}

type ConnectState = { mcp: 'ok' | 'missing' | 'stale'; skill: 'ok' | 'missing' | 'outdated'; cli: boolean }

// "Not now" lasts until the user picks the desktop app again (not just until the Agent tab remounts).
let connectNotNow = false
export const askConnectAgain = () => {
  connectNotNow = false
}

/** With the desktop app picked, the Agent tab's one line, which follows the connection: talk to it there when a
 *  session is attached, else start a new session; until OVS is set up in Claude Code, asks once to do that (the core
 *  registers OVS and installs its skill). */
export function ConnectDesktop() {
  const m = useT()
  const attached = useStudio((s) => s.agents.length > 0)
  const [st, setSt] = useState<ConnectState | null>(null)
  // The status was asked and answered (or failed): until then its one line waits as a skeleton.
  const [read, setRead] = useState(false)
  const [hidden, setHidden] = useState(connectNotNow)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    let live = true
    api
      .get<ConnectState>('/api/connect/claude')
      .then((v) => live && setSt(v))
      .catch(() => undefined)
      .finally(() => live && setRead(true))
    return () => {
      live = false
    }
  }, [])
  if (attached) return <p className="chat-empty">{m.chat.externalTalk}</p>
  if (!st) return read ? null : <Skeleton kind="lines" count={1} className="chat-skel" label={m.loading.agent} />
  if (st.mcp === 'ok' && st.skill === 'ok') return <p className="chat-empty loaded">{m.chat.externalStart}</p>
  if (hidden) return null
  const connect = async () => {
    setBusy(true)
    setError(null)
    try {
      const r = await api.post<{ state: ConnectState }>('/api/connect/claude', { actor: HUMAN })
      setSt(r.state)
    } catch (e) {
      setError(plainError(e, t()))
    } finally {
      setBusy(false)
    }
  }
  return (
    <section role="region" aria-label={m.chat.connectRegion} className="connect-desktop">
      <p>
        <strong>{m.chat.connectAsk}</strong> {m.chat.connectWhat}
      </p>
      {error && (
        <p className="error-text">
          <Reason said={error} /> {m.chat.connectFallback} <code>ovs connect claude --yes</code>
        </p>
      )}
      <div className="actions">
        <button type="button" className="primary" disabled={busy} onClick={() => void connect()}>
          {busy ? m.chat.connecting : m.chat.connect}
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() => {
            connectNotNow = true
            setHidden(true)
          }}
        >
          {m.chat.notNow}
        </button>
      </div>
    </section>
  )
}

/** A request handed to an agent outside OVS (the desktop app, Codex): shown to copy into it. */
function HandedRequest({ text }: { text: string }) {
  const m = useT()
  const [copied, setCopied] = useState(false)
  return (
    <section role="region" aria-label={m.chat.yourRequest} className="handed-request">
      <p className="hint">{m.chat.pasteRequest}</p>
      <p className="handed-text">{text}</p>
      <div className="actions">
        <button
          type="button"
          onClick={() =>
            void navigator.clipboard
              ?.writeText(text)
              .then(() => setCopied(true))
              .catch(toastError)
          }
        >
          {m.chat.copy}
        </button>
        {copied && <span className="hint">{m.chat.copied}</span>}
      </div>
    </section>
  )
}

/** "The Claude Code desktop app" for Claude Code clients; otherwise the client's own name. */
const outsideName = (client: string, m: Messages) => (/claude/i.test(client) ? m.chat.desktopApp : client)

/** One editor at a time: the desktop app asks to edit while Claude in OVS is the agent. Handing over picks the desktop
 *  app, so the picker always says who edits (the picker is the one switch; there is no "switch back" banner). */
function ControlBanner({ onChange }: { onChange: (s: AgentSettings) => void }) {
  const request = useStudio((s) => s.control.request)
  const m = useT()
  const keep = () => api.post('/api/control', { owner: 'inApp' }).catch(toastError)
  const handOver = async () => {
    askConnectAgain()
    try {
      onChange(await api.put<AgentSettings>('/api/settings', { agent: 'external' }))
    } catch (e) {
      toastError(e)
    }
  }
  if (request) {
    return (
      <div data-testid="control-banner" className="control-banner is-request">
        <p>{m.chat.wantsToEdit(outsideName(request.client, m))}</p>
        <div className="actions">
          <button type="button" className="primary" onClick={() => void handOver()}>
            {m.chat.handOver}
          </button>
          <button type="button" onClick={() => void keep()}>
            {m.chat.keepInOvs}
          </button>
        </div>
      </div>
    )
  }
  return null
}

/** `external`: the desktop app is the agent, picked or (having taken control) editing; the picker then shows it. */
function AgentPicker({ settings, external, onChange }: { settings: AgentSettings | null; external: boolean; onChange: (s: AgentSettings) => void }) {
  const [command, setCommand] = useState(settings?.customCommand ?? '')
  const [outside, setOutside] = useState<'external' | 'mcp'>(() => (localStorage.getItem(OUTSIDE_KEY) === 'mcp' ? 'mcp' : 'external'))
  const m = useT()
  const billing = settings && !external ? billingLine(settings, m) : null
  const current: PickerChoice | '' = !settings ? '' : external ? outside : pickerChoice(settings, outside)
  // What OVS offers, and a choice saved before (no longer offered) while it is the current one.
  const shown = [...OFFERED, ...(current && !OFFERED.includes(current) ? [current] : [])].flatMap((id) => PICKER.filter((c) => c.id === id))
  useEffect(() => {
    setCommand(settings?.customCommand ?? '')
  }, [settings?.customCommand])
  const save = async (patch: Partial<AgentSettings>) => {
    try {
      onChange(await api.put<AgentSettings>('/api/settings', patch))
    } catch (e) {
      toastError(e)
    }
  }
  return (
    <div className="picker">
      <label>
        <span className="picker-label">{m.chat.agent}</span>
        <select
          aria-label={m.chat.agent}
          value={current}
          disabled={!settings}
          onChange={(ev) => {
            const choice = PICKER.find((c) => c.id === ev.target.value)
            if (!choice) return
            if (choice.id === 'external' || choice.id === 'mcp') {
              localStorage.setItem(OUTSIDE_KEY, choice.id)
              setOutside(choice.id)
            }
            if (choice.id === 'external' || choice.id === 'mcp') {
              askConnectAgain()
              void save(choice.patch)
              return
            }
            // Back from the desktop app: Claude in OVS takes control, then the choice is saved.
            const back = useStudio.getState().control.owner === 'external' ? api.post('/api/control', { owner: 'inApp' }) : Promise.resolve()
            void back.then(() => save(choice.patch), toastError)
          }}
        >
          {!settings && <option value="">…</option>}
          {shown.map((c) => (
            <option key={c.id} value={c.id}>
              {m.chat.picker[c.id]}
            </option>
          ))}
        </select>
      </label>
      {billing && (
        <p data-testid="chat-billing" className="billing">
          {billing}
        </p>
      )}
      {settings?.agent === 'custom' && !external && (
        <input
          aria-label={m.chat.agentCommand}
          placeholder={m.chat.commandPlaceholder}
          value={command}
          onChange={(ev) => setCommand(ev.target.value)}
          onBlur={() => {
            if (command !== (settings.customCommand ?? '')) void save({ customCommand: command || null })
          }}
        />
      )}
    </div>
  )
}

export function ChatPanel() {
  const chat = useStudio((s) => s.chat)
  const open = openComments(useStudio((s) => s.comments))
  const [settings, setSettings] = useState<AgentSettings | null>(null)
  const [text, setText] = useState('')
  const box = useRef<HTMLTextAreaElement>(null)
  const m = useT()
  // A request handed over (the model library's Ask the agent), once: the message box gets it, under anything typed and
  // not sent yet; an agent outside OVS (no message box here) gets it to copy.
  const draft = useStudio((s) => s.agentDraft)
  const [handed, setHanded] = useState<string | null>(null)
  useEffect(() => {
    if (draft == null) return
    setText((t) => (t.trim() ? `${t}
${draft}` : draft))
    setHanded(draft)
    useStudio.setState({ agentDraft: null })
    box.current?.focus()
  }, [draft])

  useEffect(() => {
    let live = true
    api
      .get<AgentSettings>('/api/settings')
      .then((s) => live && setSettings(s))
      .catch(() => undefined)
    return () => {
      live = false
    }
  }, [])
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
  }, [grew])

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
  const agent = status.agent ?? agentName(settings, m)
  // The desktop app is the agent when it is picked, and also while it edits (it took control): the tab is then its own.
  const external = useStudio((s) => s.control.owner === 'external') || settings?.agent === 'external'
  const outsideConnected = useStudio((s) => s.agents.length > 0)
  const send = async () => {
    const t = text.trim()
    if (!t) return
    try {
      await api.post('/api/chat/prompt', { text: t })
      setText('')
    } catch (e) {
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
      <div className="chat-head">
        <AgentPicker settings={settings} external={external} onChange={setSettings} />
        {external ? (
          // The in-app agent is off by design here: say whether the outside one (the desktop app) is connected.
          <span data-testid="chat-state" className={`state ${outsideConnected ? 'state-ready' : 'state-idle'}`}>
            {outsideConnected ? m.chat.outsideConnected : m.chat.outsideNotConnected}
          </span>
        ) : (
          <span data-testid="chat-state" className={`state state-${status.state}`}>
            {lookup(m.chat.state, status.state)}
          </span>
        )}
      </div>
      <ControlBanner onChange={setSettings} />
      {external ? (
        <div className="chat-external scroll-area">
          {handed && <HandedRequest text={handed} />}
          <ConnectDesktop />
        </div>
      ) : (
        <>
          <div ref={log} className="chat-log scroll-area" aria-live="polite" onScroll={onLogScroll}>
            {chat.entries.length === 0 && status.state !== 'needsSignIn' && (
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
            {status.state === 'error' && (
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
        </>
      )}
    </div>
  )
}
