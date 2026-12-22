// "In your own app": the agent talked to in its own window (Claude Code's app or terminal, Codex, or any other). Each app
// has one row that says whether it is connected and what to do next; then what agents there are doing here, with Stop.
import { useEffect, useState } from 'react'
import { api } from '../../api'
import { appOf, clientName, inOwnApp, lastOwnAppRuns, otherApps, ownAppRuns } from '../../agents'
import { plainError } from '../../errors'
import { t, useT } from '../../i18n'
import { HUMAN, useStudio } from '../../store'
import { Grow } from '../../ui/Grow'
import { Reason } from '../../ui/Reason'
import { Skeleton } from '../../ui/Skeleton'
import { relativeWhen } from '../ConversationList'
import { AgentLogo } from './AgentLogo'

const toastError = (e: unknown) => useStudio.getState().showToast(plainError(e, t()))

/** What the core says of an app's settings (`GET /api/connect/<app>`). `stale`: they start another copy of OVS. */
type ConnectState = { mcp: 'ok' | 'missing' | 'stale'; skill: string; found: boolean }

export function OwnApp() {
  const m = useT().agentWindow.own
  return (
    <div className="own-app scroll-area">
      <p className="own-app-intro">{m.intro}</p>
      <Handed />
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
      <Doing />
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
  const text = useStudio((s) => s.handedRequest)
  const m = useT().agentWindow.own
  if (!text) return null
  return (
    <section aria-label={m.yourRequest} className="handed-request">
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

function Connected({ sessions }: { sessions: number }) {
  const m = useT().agentWindow.own
  return (
    <p className="app-row-line">
      <span className="state state-ready">{m.connected}</span>
      {sessions > 1 && <span> · {m.sessions(sessions)}</span>} <span className="app-row-next">{m.talkThere}</span>
    </p>
  )
}

function AppRow({ app }: { app: 'claude' | 'codex' }) {
  const all = useT()
  const m = all.agentWindow.own
  const sessions = useStudio((s) => s.agents.filter((a) => inOwnApp(a) && appOf(a.client) === app).length)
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
  const setUp = st?.mcp === 'ok'
  // Set up by an older OVS: its skills are brought up to date by the same request.
  const update = setUp && st.skill !== 'ok'
  const offer = update || (sessions === 0 && ((st && !setUp) || failed))
  return (
    <article data-testid={`app-${app}`} className="app-row" aria-label={name}>
      <AgentLogo of={app} />
      <div className="app-row-text">
        <p className="app-row-name">
          {name} <span className="app-row-where">{m.where[app]}</span>
        </p>
        {sessions > 0 ? (
          <Connected sessions={sessions} />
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
            <Connected sessions={o.sessions} />
          </div>
        </article>
      ))}
      <article data-testid="app-other" className="app-row" aria-label={m.other}>
        <AgentLogo of="other" />
        <div className="app-row-text">
          <p className="app-row-name">
            {m.other} <span className="app-row-where">{m.where.other}</span>
          </p>
          <p className="app-row-line">{m.sendThis}</p>
          <div className="copy-line">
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
        </div>
      </article>
    </>
  )
}

/** The open runs of agents in their own apps, and the last ones they finished: so the window is never empty. */
function Doing() {
  const all = useT()
  const m = all.agentWindow.own
  const work = useStudio((s) => s.agentWork)
  const history = useStudio((s) => s.history)
  const chatWorking = useStudio((s) => s.chat.status.state === 'working')
  const now = ownAppRuns(work, chatWorking)
  const last = lastOwnAppRuns(history, 3)
  const post = (path: string) => void api.post(path, {}).catch(toastError)
  return (
    <section aria-labelledby="own-app-doing" className="doing">
      <h3 id="own-app-doing">{m.doing}</h3>
      {work.stopped && work.editing.length === 0 && (
        <div className="doing-stopped">
          <span>{all.agentWork.stopped}</span>
          <button type="button" onClick={() => post('/api/agent-work/resume')}>
            {all.agentWork.resume}
          </button>
        </div>
      )}
      {now.length + last.length === 0 && <p className="hint">{m.nothing}</p>}
      <ul>
        {now.map((r, i) => (
          <li key={r.runId} data-testid="doing-now" className="doing-row is-now">
            <span className="talk-dot is-working" aria-hidden="true" />
            <span className="doing-what">{r.description}</span>
            <span className="doing-who">{clientName(r.actor)}</span>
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
            <span className="doing-what">{r.description}</span>
            <span className="doing-who">
              {clientName(r.actor.name)} · {relativeWhen(r.endedAt!, new Date(), all)}
            </span>
          </li>
        ))}
      </ul>
    </section>
  )
}
