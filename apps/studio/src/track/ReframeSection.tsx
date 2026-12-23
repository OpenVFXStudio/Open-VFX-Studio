// Reframe in the Video tab: a clip whose picture has another shape than the frame keeps someone in it, or is shown whole.
import { useEffect } from 'react'
import { api } from '../api'
import { cutItem } from '../cut/state'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { NeedsModelMark } from '../needs/NeedsModel'
import { openNeedsModel, useHasModel } from '../needs/state'
import { agentBusy, useStudio } from '../store'
import { findNeed, findPerson, pointAt, pointNeed, reframeJob, showWhole, useReframe, type Whole } from './reframe'
import '../styles/track.css'

export function ReframeSection() {
  const m = useT()
  const w = m.reframe
  useStudio((s) => s.sequences)
  useStudio((s) => s.selection)
  const held = useStudio(agentBusy)
  const all = useStudio((s) => s.jobs)
  const { pointing, jobs } = useReframe()
  const canFind = useHasModel('detect')
  const canOutline = useHasModel('segment')
  const f = cutItem(useStudio.getState())
  const id = f?.item.id
  // Folded away or another item chosen: nothing is pointed at any more.
  useEffect(() => () => useReframe.setState({ pointing: null }), [id])
  if (!f || !id) return null
  const job = reframeJob(all, jobs, id, f.seq.id)
  if (job)
    return (
      <div className="cut-section">
        <p className="cut-hint" role="status">
          {w.working(formats().percent(Math.round(job.progress * 100)))}
        </p>
        <progress className="track-progress" max={1} value={job.progress} aria-label={w.title} />
        <div className="cut-row">
          <button type="button" className="prop-toggle" onClick={() => void api.post(`/api/jobs/${job.id}/cancel`, {}).catch((e) => useStudio.getState().showToast(plainError(e, m)))}>
            {m.track.steady.cancel}
          </button>
        </div>
      </div>
    )
  const open = (run: () => unknown) => () => (f.locked ? useStudio.getState().showToast(m.cut.locked) : void run())
  const area = open(() => pointAt(id, 'area'))
  const find = findNeed(canFind, area)
  const point = pointNeed(area)
  const on = (method: string) => pointing?.item === id && pointing.method === method
  const tool = (key: 'find' | 'point' | 'area' | Whole, run: () => void, pressed?: boolean) => (
    <button type="button" className={pressed ? 'prop-toggle on' : 'prop-toggle'} aria-pressed={pressed} title={w.why[key === 'bars' ? 'whole' : key]} disabled={held} onClick={run}>
      {w[key === 'bars' ? 'whole' : key]}
    </button>
  )
  return (
    <div className="cut-section">
      <p className="cut-hint">{w.hint}</p>
      <div className="cut-row">
        {tool('find', canFind === false || canOutline === false ? () => openNeedsModel(find) : open(() => findPerson(f.seq.id, id, find)))}
        {tool('point', canOutline === false ? () => openNeedsModel(point) : open(() => pointAt(id, 'object')), on('object'))}
        {/* For both: neither works without it. */}
        <NeedsModelMark need={find} />
      </div>
      <div className="cut-row">
        {tool('area', area, on('area'))}
        {tool('bars', open(() => showWhole(f.seq.id, id, 'bars')))}
        {tool('blur', open(() => showWhole(f.seq.id, id, 'blur')))}
      </div>
    </div>
  )
}
