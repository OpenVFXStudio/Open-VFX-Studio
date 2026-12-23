// "In your own app": the agent talked to in its own window (Claude Code's app or terminal, Codex, or any other). Each app
// has one row that says whether it is connected and what to do next; then what agents there are doing here, with Stop.
import { useEffect, useRef, useState } from 'react'
import { api } from '../../api'
import { appOf, clientName, inOwnApp, lastOwnAppRuns, otherApps, ownAppRuns } from '../../agents'
import { plainError } from '../../errors'
import { t, useT } from '../../i18n'
import { HUMAN, useStudio } from '../../store'
import { Grow } from '../../ui/Grow'
import { Reason } from '../../ui/Reason'
import { Skeleton } from '../../ui/Skeleton'
import { relativeWhen } from '../ConversationList'
import { openComments } from '../EditsPanel'
import { AgentLogo } from './AgentLogo'

const toastError = (e: unknown) => useStudio.getState().showToast(plainError(e, t()))

/** What the core says of an app's settings (`GET /api/connect/<app>`). `stale`: they start another copy of OVS. */
type ConnectState = { mcp: 'ok' | 'missing' | 'stale' | 'outdated'; skill: string; found: boolean }

export function OwnApp() {
  const m = useT().agentWindow.own
  return (
    <div className="own-app scroll-area">
      <p className="own-app-intro">{m.intro}</p>
      <Handed />
      <Doing />
      <section aria-labelledby="own-app-apps">
        <h3 id="own-app-apps" className="sr-only">
          {m.apps}
        </h3>
        <div className="own-app-rows">
          <AppRow app="claude" />
          <AppRow app="codex" />
          <OtherApps />
        </div>
      </section>
    </div>
  )
}

function CopyButton({ text, label }: { text: string; label: string }) {
  const m = useT().agentWindow.own
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = setTimeout(() => setCopied(false), 2500)
    return () => clearTimeout(timer)
  }, [copied])
  return (
    <button
      type="button"
      className="copy"
      aria-label={copied ? m.copied : label}
      onClick={() => void navigator.clipboard.writeText(text).then(() => setCopied(true), toastError)}
    >
      {copied ? m.copied : m.copy}
    </button>
  )
}

/** A request from elsewhere in OVS (the model library's Ask the agent), to paste into the agent's own app. */
function Handed() {
  const m = useT().agentWindow.own
  // The sentence about the requests left as comments goes once they are all done.
  const text = useStudio((s) => (s.handedRequest === m.doRequests && openComments(s.comments) === 0 ? null : s.handedRequest))
  // The message box that had the focus went with the other tab: the focus goes on to Copy.
  const card = useRef<HTMLElement>(null)
  useEffect(() => {
    if (text && document.activeElement === document.body) card.current?.querySelector('button')?.focus({ preventScroll: true })
  }, [text])
  if (!text) return null
  return (
    <section ref={card} aria-label={m.yourRequest} className="handed-request">
      <p className="hint">{m.pasteRequest}</p>
      <p className="handed-text">{text}</p>
      <div className="actions">
        <CopyButton text={text} label={m.copyRequest} />
        <button type="button" className="link" onClick={() => useStudio.setState({ handedRequest: null })}>
          {m.requestDone}
        </button>
      </div>
    </section>
  )
}

function Connected({ sessions, working }: { sessions: number; working: boolean }) {
  const all = useT()
  const m = all.agentWindow.own
  return (
    <p className="app-row-line">
      {working ? <span className="state state-working">{all.chat.state.working}</span> : <span className="state state-ready">{m.connected}</span>}
      {sessions > 1 && <span> · {m.sessions(sessions)}</span>}
    </p>
  )
}

/** The names of the agents that have a run open from their own apps. */
const useAtWork = () => {
  const work = useStudio((s) => s.agentWork)
  const chatWorking = useStudio((s) => s.chat.status.state === 'working')
  return ownAppRuns(work, chatWorking).map((r) => r.actor)
}

function AppRow({ app }: { app: 'claude' | 'codex' }) {
  const all = useT()
  const m = all.agentWindow.own
  const sessions = useStudio((s) => s.agents.filter((a) => inOwnApp(a) && appOf(a.client) === app).length)
  const working = useAtWork().some((name) => appOf(name) === app)
  const [st, setSt] = useState<ConnectState | null>(null)
  const [failed, setFailed] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    let live = true
    api
      .get<ConnectState>(`/api/connect/${app}`)
      .then((v) => live && (setSt(v), setFailed(false)))
      .catch(() => live && setFailed(true))
    return () => {
      live = false
    }
  }, [app, sessions])
  const name = app === 'claude' ? 'Claude Code' : 'Codex'
  const connect = async () => {
    setBusy(true)
    setError(null)
    try {
      setSt((await api.post<{ state: ConnectState }>(`/api/connect/${app}`, { actor: HUMAN })).state)
    } catch (e) {
      setError(plainError(e, t()))
    } finally {
      setBusy(false)
    }
  }
  const setUp = st?.mcp === 'ok' || st?.mcp === 'outdated'
  // Set up by an older OVS: its skills and its entry are brought up to date by the same request.
  const update = setUp && (st.skill !== 'ok' || st.mcp !== 'ok')
  const offer = update || (sessions === 0 && ((st && !setUp) || failed))
  return (
    <article data-testid={`app-${app}`} className="app-row" aria-label={name}>
      <AgentLogo of={app} />
      <div className="app-row-text">
        <p className="app-row-name">
          {name} <span className="app-row-where">{m.where[app]}</span>
        </p>
        {sessions > 0 ? (
          <Connected sessions={sessions} working={working} />
        ) : setUp ? (
          <p className="app-row-line">
            <span className="state">{m.setUp}</span> <span className="app-row-next">{m.startThere}</span>
          </p>
        ) : st || failed ? (
          <p className="app-row-line">
            <span className="state">{st?.mcp === 'stale' ? m.stale : st && !st.found ? m.notFound : m.notSetUp}</span>
          </p>
        ) : (
          <Skeleton kind="lines" count={1} className="app-row-skel" label={all.loading.agent} />
        )}
        {error && (
          <p className="error-text" role="alert">
            <Reason said={error} /> {m.fallback} <code>ovs connect {app} --yes</code>
          </p>
        )}
      </div>
      {offer && (
        <button type="button" disabled={busy} aria-label={update ? m.updateApp(name) : m.connectApp(name)} title={update ? m.updateWhat : m.connectWhat} onClick={() => void connect()}>
          {busy ? m.connecting : update ? m.update : m.connect}
        </button>
      )}
    </article>
  )
}

/** Any other agent: one row for each that is connected, then how to connect one: a sentence to send it, and for those who
 *  set theirs up by hand, what its settings need (the one place that says MCP). */
function OtherApps() {
  const m = useT().agentWindow.own
  const agents = useStudio((s) => s.agents)
  const others = otherApps(agents)
  const atWork = useAtWork().map((name) => clientName(name))
  const [how, setHow] = useState(false)
  const toCopy = useRef<HTMLDivElement>(null)
  // Its button goes away as this opens: the keyboard goes on at Copy.
  useEffect(() => {
    if (how) toCopy.current?.querySelector('button')?.focus()
  }, [how])
  const [open, setOpen] = useState(false)
  const [launch, setLaunch] = useState<{ command: string; args: string[] } | null>(null)
  useEffect(() => {
    if (!open || launch) return
    let live = true
    api
      .get<{ command: string; args: string[] }>('/api/connect/other')
      .then((l) => live && setLaunch(l))
      .catch(toastError)
    return () => {
      live = false
    }
  }, [open, launch])
  return (
    <>
      {others.map((o) => (
        <article key={o.name} className="app-row" aria-label={o.name}>
          <AgentLogo of="other" />
          <div className="app-row-text">
            <p className="app-row-name">{o.name}</p>
            <Connected sessions={o.sessions} working={atWork.includes(o.name)} />
          </div>
        </article>
      ))}
      <article data-testid="app-other" className="app-row" aria-label={m.other}>
        <AgentLogo of="other" />
        <div className="app-row-text">
          <p className="app-row-name">
            {m.other} <span className="app-row-where">{m.where.other}</span>
          </p>
          <Grow open={how} id="own-app-other">
            <p className="app-row-line">{m.sendThis}</p>
            <div ref={toCopy} className="copy-line">
              <p className="copy-text">{m.sentence}</p>
              <CopyButton text={m.sentence} label={m.copySentence} />
            </div>
            <button type="button" className="link" aria-expanded={open} aria-controls="own-app-by-hand" onClick={() => setOpen(!open)}>
              {m.byHand}
            </button>
            <Grow open={open} id="own-app-by-hand">
              <div className="by-hand">
                <p>{m.addServer}</p>
                {launch && (
                  <dl>
                    <dt>{m.command}</dt>
                    <dd>
                      <code>{launch.command}</code>
                      <CopyButton text={launch.command} label={m.copyCommand} />
                    </dd>
                    <dt>{m.args}</dt>
                    <dd>
                      <code>{launch.args.join(' ')}</code>
                    </dd>
                  </dl>
                )}
              </div>
            </Grow>
          </Grow>
        </div>
        {!how && (
          <button type="button" aria-label={m.connectOther} aria-expanded={false} aria-controls="own-app-other" onClick={() => setHow(true)}>
            {m.connect}
          </button>
        )}
      </article>
    </>
  )
}

/** The open runs of agents in their own apps, else the last ones they finished. Nothing before the first. */
function Doing() {
  const all = useT()
  const m = all.agentWindow.own
  const work = useStudio((s) => s.agentWork)
  const history = useStudio((s) => s.history)
  const chatWorking = useStudio((s) => s.chat.status.state === 'working')
  const now = ownAppRuns(work, chatWorking)
  const last = now.length > 0 ? [] : lastOwnAppRuns(history, 3)
  const post = (path: string) => void api.post(path, {}).catch(toastError)
  const stopped = work.stopped && work.editing.length === 0
  if (now.length + last.length === 0 && !stopped) return null
  return (
    <section aria-labelledby="own-app-doing" className="doing">
      <h3 id="own-app-doing">{now.length > 0 ? m.doing : m.did}</h3>
      {stopped && (
        <div className="doing-stopped">
          <span>{all.agentWork.stopped}</span>
          <button type="button" onClick={() => post('/api/agent-work/resume')}>
            {all.agentWork.resume}
          </button>
        </div>
      )}
      <ul>
        {now.map((r, i) => (
          <li key={r.runId} data-testid="doing-now" className="doing-row is-now">
            <span className="talk-dot is-working" aria-hidden="true" />
            <span className="doing-text">
              <span className="doing-what">{r.description}</span>
              <span className="doing-who">{clientName(r.actor)}</span>
            </span>
            {/* Stop ends all agent work at once, so there is one. */}
            {i === 0 && (
              <button type="button" onClick={() => post('/api/agent-work/stop')}>
                {all.agentWork.stop}
              </button>
            )}
          </li>
        ))}
        {last.map((r) => (
          <li key={r.id} data-testid="doing-done" className="doing-row">
            <span className="talk-dot" aria-hidden="true" />
            <span className="doing-text">
              <span className="doing-what">{r.description}</span>
              <span className="doing-who">
                {clientName(r.actor.name)} · {relativeWhen(r.endedAt!, new Date(), all)}
              </span>
            </span>
          </li>
        ))}
      </ul>
    </section>
  )
}
