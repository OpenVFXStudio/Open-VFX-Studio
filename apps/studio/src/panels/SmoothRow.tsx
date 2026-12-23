// Smooth in the Speed tab (Open-VFX-Studio-dev specs/2026-12-23-job-frames-between.md): a slowed clip shows a frame for every
// frame of the timeline, the file's own where it has them and a model's in between. Making them is a job of the core; off is
// one press, and what was made stays for the next time.
import { useEffect, type ReactNode } from 'react'
import type { ClipItem } from '@ovs/project'
import { api } from '../api'
import { plainError } from '../errors'
import { t as words, useT } from '../i18n'
import { formats } from '../i18n/format'
import { NeedsModelMark } from '../needs/NeedsModel'
import { askedForModel, openNeedsModel, useModelsAt, type Need } from '../needs/state'
import { smoothingOf, useSmoothStatus } from '../smooth/state'
import { HUMAN, useStudio } from '../store'
import { useInspected } from '../workspace/inspected'
import { othersOf } from '../workspace/together'
import { JobModel, useJobModels } from './JobModel'

const toast = (e: unknown) => useStudio.getState().showToast(plainError(e, words()))
const need = (): Need => ({ tool: words().properties.smooth.title, job: 'frames-between' })

/** After this long without another change what is missing is made. */
const REST_MS = 1000
/** What was made by itself once: a job that was cancelled or failed does not start over. */
const begun = new Set<string>()

/** The other chosen clips that play at a speed of their own; with `smooth`, only those that are smooth already. */
const besides = (item: string, smooth?: true): string[] =>
  othersOf(useStudio.getState(), item, ({ item: c, asset, picture }) => c.type === 'clip' && picture && c.speed !== undefined && asset?.kind === 'video' && (!smooth || c.smooth === true)).map((c) => c.item.id)
const asked = (sequence: string, items: string[], on: boolean) => api.post('/api/smooth', { sequence, items, on, actor: HUMAN }).catch((e) => askedForModel(e, need()) || toast(e))

/** `children`: the toggles it stands beside. */
export function SmoothRow({ sequence, item, held, children }: { sequence: string; item: ClipItem; held: boolean; children: ReactNode }) {
  const m = useT()
  const w = m.properties.smooth
  const { status, now } = useSmoothStatus(sequence, item, useModelsAt())
  const job = useStudio((s) => smoothingOf(s.jobs, item))
  const on = !!item.smooth
  // The sound of a video on a sound track shows no frames.
  const heard = useInspected()?.track.kind === 'audio'
  const useful = !!status?.useful && !heard
  const lacks = useful && status.needsModel && !status.ready && !status.model
  const missing = useful && on && !status.ready && !job
  const shows = JSON.stringify([sequence, item.id, item.asset, item.speed, item.speedFrom, item.speedCut, item.duration, item.in, item.out])
  const make = missing && now && !lacks && !held
  useEffect(() => {
    if (!make || begun.has(shows)) return
    const timer = setTimeout(() => {
      begun.add(shows)
      void asked(sequence, [item.id, ...besides(item.id, true)], true)
    }, REST_MS)
    return () => clearTimeout(timer)
  }, [make, shows, sequence, item.id])
  return (
    <>
      <div className="prop-row">
        <span className="prop-label" aria-hidden="true" />
        <div className="prop-toggles">
          {children}
          {useful && !job && (
            <button type="button" aria-pressed={on} className={on ? 'prop-toggle on' : 'prop-toggle'} disabled={held} onClick={() => (!on && lacks ? openNeedsModel(need()) : void asked(sequence, [item.id, ...besides(item.id)], !on))}>
              {w.title}
            </button>
          )}
          {lacks && !job && <NeedsModelMark need={need()} />}
        </div>
      </div>
      {useful && (
        <div className="smooth-tool">
          {job && (
            <div className="noise-actions">
              <progress value={job.progress} max={1} aria-label={m.jobs.kinds.smooth(job.subject ?? '')} />
              <span className="noise-far">{job.state === 'queued' ? m.jobs.step.waiting : formats().percent(job.progress * 100)}</span>
              <button type="button" className="snd-reset" onClick={() => void api.post(`/api/jobs/${encodeURIComponent(job.id)}/cancel`).catch(toast)}>
                {m.jobs.cancel}
              </button>
            </div>
          )}
          <p className="snd-note">
            {missing ? w.notYet : on && status.ready && (item.mask || item.steady) ? w.plain : w.hint}
            {!on && !status.ready && status.seconds != null && ` (${m.jobs.about(status.seconds)})`}
          </p>
          {status.needsModel && <Models held={held} />}
        </div>
      )}
    </>
  )
}

/** Which model makes them, when several can. */
function Models({ held }: { held: boolean }) {
  const [models, pick] = useJobModels()
  const m = useT()
  const those = models['frames-between']
  return those && those.length > 1 ? <JobModel tool={m.properties.smooth.title} models={those} held={held} onPick={(id) => pick('frames-between', id)} /> : null
}
