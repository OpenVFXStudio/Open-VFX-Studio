// While an agent edits, the middle of the timeline's bar says who and what, and offers Stop; after Stop it offers to let
// agents edit again (spec: Open-VFX-Studio-dev specs/2026-12-07-agent-chains-design.md). It takes the hint's place, so
// nothing moves. Not a dialog: playback, comments and the side panels keep working.
import { useEffect, useState } from 'react'
import { agentName } from '../agents'
import { api } from '../api'
import { plainError } from '../errors'
import { t as words, useT } from '../i18n'
import { useStudio } from '../store'
import { Leave } from '../ui/Leave'

/** How long a run must be open before the bar says so (an agent that forgot to end it). */
const LONG_SEC = 10 * 60

export function AgentWorkBar() {
  const work = useStudio((s) => s.agentWork)
  const all = useT()
  const m = all.agentWork
  // A clock for "open for N min" (the core sends how long when the run began; this keeps counting).
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 30_000)
    return () => clearInterval(t)
  }, [])
  const post = async (path: string) => {
    try {
      await api.post(path, {})
    } catch (e) {
      useStudio.getState().showToast(plainError(e, words()))
    }
  }
  if (work.stopped && work.editing.length === 0)
    return (
      <Leave>
        <div className="agent-bar agent-bar-stopped" role="status">
          <span className="agent-bar-text" title={m.stopped}>
            {m.stopped}
          </span>
          <button className="primary" onClick={() => void post('/api/agent-work/resume')}>
            {m.resume}
          </button>
        </div>
      </Leave>
    )
  const first = work.editing[0]
  if (!first) return <Leave>{null}</Leave>
  const open = first.sinceSec + Math.max(0, now - (work.heardAt ?? now)) / 1000
  const long = open >= LONG_SEC ? m.openFor(Math.round(open / 60)) : ''
  return (
    <Leave>
      <div className="agent-bar" role="status">
        <span className="agent-bar-text" title={m.editing(agentName(first.actor, all), first.description) + long}>
          {m.editing(agentName(first.actor, all), first.description)}
          {long}
        </span>
        <button onClick={() => void post('/api/agent-work/stop')}>
          {m.stop}
        </button>
      </div>
    </Leave>
  )
}
