// The Steady section of the Video tab: takes the shake out of a clip. OVS measures the clip itself (no model); the core
// works out how far the picture must be enlarged for no edge to show (core: track/steady.rs).
import { useState } from 'react'
import { api } from '../api'
import { cutItem } from '../cut/state'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { KeyedRow } from '../panels/KeyedRow'
import { agentBusy, HUMAN, useStudio, type Job } from '../store'
import '../styles/track.css'

/** The clip's job, by item: found again when the clip is chosen again. */
const jobs = new Map<string, string>()

export function SteadySection() {
  const m = useT()
  useStudio((s) => s.sequences)
  useStudio((s) => s.selection)
  const held = useStudio(agentBusy)
  const all = useStudio((s) => s.jobs)
  const [asking, setAsking] = useState(false)
  const f = cutItem(useStudio.getState())
  if (!f || f.item.type !== 'clip') return null
  const { item } = f
  const job = all.find((j) => j.id === jobs.get(item.id) && (j.state === 'queued' || j.state === 'running'))
  const set = async (amount: number | null) => {
    const s = useStudio.getState()
    if (f.locked) return s.showToast(m.cut.locked)
    setAsking(true)
    try {
      const r = await api.post<{ job?: Job }>('/api/track/steady', { item: item.id, sequence: f.seq.id, amount, actor: HUMAN })
      if (r.job) jobs.set(item.id, r.job.id)
    } catch (e) {
      s.showToast(plainError(e, m))
    } finally {
      setAsking(false)
    }
  }
  const { percent } = formats()
  if (job)
    return (
      <div className="cut-section">
        <p className="cut-hint" role="status">
          {m.track.steady.measuring(percent(Math.round(job.progress * 100)))}
        </p>
        <progress className="track-progress" max={1} value={job.progress} aria-label={m.track.steady.title} />
        <div className="cut-row">
          <button type="button" className="prop-toggle" onClick={() => void api.post(`/api/jobs/${job.id}/cancel`, {}).catch((e) => useStudio.getState().showToast(plainError(e, m)))}>
            {m.track.steady.cancel}
          </button>
        </div>
      </div>
    )
  const steady = item.steady
  if (!steady)
    return (
      <div className="cut-section">
        <p className="cut-hint">{m.track.steady.hint}</p>
        <div className="cut-row">
          <button type="button" className="prop-toggle" disabled={held || asking} onClick={() => void set(1)}>
            {m.track.steady.go}
          </button>
        </div>
      </div>
    )
  return (
    <div className="cut-section">
      <KeyedRow key={item.id} id="steady" label={m.track.steady.amount} keyed={steady.amount} keyFrame={0} range={{ from: 0, to: 0 }} onItem factor={100} min={5} max={100} step={1} unit={m.properties.unit.percent} held={held || asking} keys={false} onChange={(v) => typeof v === 'number' && void set(v)} onJump={() => undefined} />
      <div className="cut-row">
        <span className="cut-hint">{m.track.steady.zoom(percent(Math.round((steady.zoom - 1) * 100)))}</span>
        <button type="button" className="prop-toggle cut-end" disabled={held || asking} onClick={() => void set(null)}>
          {m.track.steady.remove}
        </button>
      </div>
    </div>
  )
}
