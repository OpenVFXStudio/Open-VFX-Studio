// The export queue: what is being made, what waits (its order, taking one out) and what is finished (show in folder).
// Renders share the GPU lane, one at a time, so the queue is the render jobs in their order.
import { api } from '../api'
import { canReveal, reveal } from '../desktop'
import { plainError } from '../errors'
import { t as words, useT } from '../i18n'
import { formats } from '../i18n/format'
import { useStudio, type Job } from '../store'
import { jobFailure } from './JobFailure'
import { fmtEta, renderedFile } from './JobsPanel'
import '../styles/media.css'

/** The renders in the order they are made: finished, running, then waiting ones by their place (one added after the
 *  order was changed has none yet, and is last). */
export function exportQueue(jobs: Job[]): { ended: Job[]; running: Job[]; waiting: Job[] } {
  const renders = jobs.filter((j) => j.kind === 'render')
  const place = (j: Job) => j.place ?? Number.MAX_SAFE_INTEGER
  return {
    ended: renders.filter((j) => j.state === 'done' || j.state === 'failed'),
    running: renders.filter((j) => j.state === 'running'),
    waiting: renders.filter((j) => j.state === 'queued').map((j, i) => ({ j, i })).sort((a, b) => place(a.j) - place(b.j) || a.i - b.i).map((x) => x.j),
  }
}

const Arrow = ({ up }: { up?: boolean }) => (
  <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
    <path d={up ? 'M2.5 7.5 6 4l3.5 3.5' : 'M2.5 4.5 6 8l3.5-3.5'} fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
)

export function ExportQueue() {
  const jobs = useStudio((s) => s.jobs)
  const m = useT()
  const q = m.exportQueue
  const { ended, running, waiting } = exportQueue(jobs)
  if (ended.length + running.length + waiting.length === 0) return null
  const post = async (path: string, body?: unknown) => {
    try {
      await api.post(path, body)
    } catch (e) {
      useStudio.getState().showToast(plainError(e, words()))
    }
  }
  const job = (j: Job) => `/api/jobs/${encodeURIComponent(j.id)}`
  const show = async (file: string) => {
    if (!(await reveal(file))) useStudio.getState().showToast(words().jobs.showInFolderFailed)
  }
  const name = (j: Job) => j.subject ?? j.label
  const row = (j: Job, k = 0) => {
    const file = renderedFile(j)
    return (
      <li key={j.id} data-testid="export-row" className={`xq-row xq-${j.state}`}>
        <span className="xq-name" title={file ?? name(j)}>
          {name(j)}
        </span>
        {j.state === 'running' && (
          <>
            <progress value={j.progress} max={1} aria-label={name(j)} />
            <span className="xq-note">
              {formats().percent(j.progress * 100)}{j.etaSec == null ? '' : ` · ${fmtEta(j.etaSec, m)}`}
            </span>
          </>
        )}
        {j.state === 'queued' && (
          <>
            <span className="xq-note">{q.waiting}</span>
            <button type="button" className="xq-icon" aria-label={q.up(name(j))} title={q.upShort} disabled={k === 0} onClick={() => void post(`${job(j)}/move`, { to: k - 1 })}>
              <Arrow up />
            </button>
            <button type="button" className="xq-icon" aria-label={q.down(name(j))} title={q.downShort} disabled={k === waiting.length - 1} onClick={() => void post(`${job(j)}/move`, { to: k + 1 })}>
              <Arrow />
            </button>
          </>
        )}
        {(j.state === 'running' || j.state === 'queued') && (
          <button type="button" aria-label={q.cancel(name(j))} onClick={() => void post(`${job(j)}/cancel`)}>
            {m.jobs.cancel}
          </button>
        )}
        {j.state === 'done' && <span className="xq-note">{m.jobs.state.done}</span>}
        {file && canReveal() && (
          <button type="button" onClick={() => void show(file)}>
            {m.jobs.showInFolder}
          </button>
        )}
        {j.state === 'failed' && <span className="xq-note error">{jobFailure(j, m).say}</span>}
      </li>
    )
  }
  return (
    <section className="export-queue" aria-labelledby="export-queue-title">
      <h3 id="export-queue-title">{q.title}</h3>
      <ul>
        {ended.slice(-3).map((j) => row(j))}
        {running.map((j) => row(j))}
        {waiting.map(row)}
      </ul>
    </section>
  )
}
