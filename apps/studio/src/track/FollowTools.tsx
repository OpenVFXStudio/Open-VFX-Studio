// The two tools that pin something to what moves in the picture: Follow object (the person's models) and Follow area (the
// picture itself), with whether size and turn come along. In the Video tab for a clip or a scene, and under a drawn mask.
import { useEffect } from 'react'
import { api } from '../api'
import { cutItem } from '../cut/state'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { NeedsModelMark } from '../needs/NeedsModel'
import { openNeedsModel, useHasModel } from '../needs/state'
import { itemEnd } from '@ovs/project'
import { agentBusy, useStudio } from '../store'
import { begin, followJob, objectNeed, useFollow, type Method, type Target } from './follow'
import '../styles/track.css'

export function FollowSection() {
  const m = useT()
  useStudio((s) => s.sequences)
  useStudio((s) => s.selection)
  const f = cutItem(useStudio.getState())
  const id = f?.item.id
  // Folded away or another item chosen: nothing is pointed at any more.
  useEffect(() => () => useFollow.setState({ pointing: null }), [id])
  if (!f) return null
  return (
    <div className="cut-section">
      <p className="cut-hint">{m.track.follow.hint}</p>
      <FollowTools target={{ item: f.item.id }} />
    </div>
  )
}

export function FollowTools({ target }: { target: Target }) {
  const m = useT()
  const w = m.track.follow
  const held = useStudio(agentBusy)
  const all = useStudio((s) => s.jobs)
  const playhead = useStudio((s) => s.playhead)
  const { pointing, size, turn, jobs } = useFollow()
  const canTrack = useHasModel('track-points')
  const canOutline = useHasModel('segment')
  const f = cutItem(useStudio.getState())
  if (!f || f.item.id !== target.item) return null
  const job = followJob(all, jobs, target)
  if (job)
    return (
      <>
        <p className="cut-hint" role="status">
          {w.following(formats().percent(Math.round(job.progress * 100)))}
        </p>
        <progress className="track-progress" max={1} value={job.progress} aria-label={w.title} />
        <div className="cut-row">
          <button type="button" className="prop-toggle" onClick={() => void api.post(`/api/jobs/${job.id}/cancel`, {}).catch((e) => useStudio.getState().showToast(plainError(e, m)))}>
            {m.track.steady.cancel}
          </button>
        </div>
      </>
    )
  const off = held || playhead < f.item.start || playhead >= itemEnd(f.item)
  const on = (method: Method) => !target.shape && pointing?.target.item === target.item && pointing.method === method
  const press = (method: Method) => {
    if (f.locked) return useStudio.getState().showToast(m.cut.locked)
    begin(target, method)
  }
  const need = objectNeed(canTrack, () => press('area'))
  const missing = canTrack === false || canOutline === false
  const tool = (method: Method) => (
    <button type="button" className={on(method) ? 'prop-toggle on' : 'prop-toggle'} aria-pressed={target.shape ? undefined : on(method)} title={w.why[method]} disabled={off} onClick={() => (method === 'object' && missing ? openNeedsModel(need) : press(method))}>
      {w[method]}
    </button>
  )
  const also = (key: 'size' | 'turn', yes: boolean) => (
    <button type="button" className={yes ? 'prop-toggle on' : 'prop-toggle'} aria-pressed={yes} title={w.why[key]} onClick={() => useFollow.setState({ [key]: !yes })}>
      {w[key]}
    </button>
  )
  return (
    <>
      <div className="cut-row">
        {tool('object')}
        <NeedsModelMark need={need} />
        {tool('area')}
      </div>
      <div className="cut-row" role="group" aria-label={w.also}>
        <span className="cut-hint">{w.also}</span>
        {also('size', size)}
        {also('turn', turn)}
      </div>
    </>
  )
}
