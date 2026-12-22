// GPU / background work queue with progress, ETA and cancel.
import { api } from '../api'
import { plainError } from '../errors'
import { canReveal, reveal } from '../desktop'
import { t as words, useT, type Messages } from '../i18n'
import { formats } from '../i18n/format'
import { useStudio, type Job } from '../store'
import { Refusal } from './AccountSettings'
import { EmptyState } from './EmptyState'
import { JobFailure } from './JobFailure'

/** The video a finished render wrote. */
export const renderedFile = (j: Job): string | null => {
  const out = (j.result as { outFile?: unknown } | null)?.outFile
  return j.kind === 'render' && j.state === 'done' && typeof out === 'string' ? out : null
}

export const fmtEta = (s: number, m: Messages): string => (s >= 90 ? m.jobs.minutesLeft(Math.round(s / 60)) : m.jobs.secondsLeft(Math.round(s)))
/** A chain's steps and its time left (spec: agent chains). */
type ChainResult = { etaSec?: number | null; guess?: boolean; steps?: { tool: string; state: string; jobId?: string }[] }
const chainOf = (j: Job): ChainResult | null => (j.kind === 'chain' && j.result && typeof j.result === 'object' ? (j.result as ChainResult) : null)
const toolWord = (tool: string, m: Messages): string => (Object.hasOwn(m.chat.ovsTool, tool) ? m.chat.ovsTool[tool as keyof Messages['chat']['ovsTool']] : tool)
const stepWord = (state: string, m: Messages): string => (Object.hasOwn(m.jobs.step, state) ? m.jobs.step[state as keyof Messages['jobs']['step']] : state)

/** The job's line in the user's language (its kind and subject), else the core's English label. */
export const jobLine = (j: Job, m: Messages): string => {
  // An add-on install with no name says its id (the core's label ends with it).
  const subject = j.subject ?? (j.kind === 'install-addon' && j.label.startsWith('Install add-on ') ? j.label.slice('Install add-on '.length) : undefined)
  // A pipeline job that runs a technique says so (the core's label starts "Technique: ").
  const kind = j.kind === 'pipeline' && j.label.startsWith('Technique: ') ? 'technique' : j.kind
  return subject !== undefined && Object.hasOwn(m.jobs.kinds, kind) ? m.jobs.kinds[kind as keyof Messages['jobs']['kinds']](subject) : j.label
}

/** Work that readies media for playback (proxies, thumbnails, waveforms, a speed clip's reversed preview and sound):
 *  once done, one row says how many files are ready, instead of a done row per file and kind. */
const PREPARE = new Set(['proxy', 'thumbs', 'waveform', 'speed-preview'])
const prepared = (j: Job): boolean => PREPARE.has(j.kind) && j.state === 'done'

const stateWord = (state: string, m: Messages): string => (Object.hasOwn(m.jobs.state, state) ? m.jobs.state[state as keyof Messages['jobs']['state']] : state)

/** " · 42s left" from the job's progress; a chain's own estimate says "about" when part of it is a guess. */
const timeLeft = (j: Job, m: Messages): string => {
  const c = chainOf(j)
  const eta = c ? (c.etaSec ?? null) : j.etaSec
  if (eta == null) return ''
  return ` · ${c?.guess ? m.jobs.about(eta) : fmtEta(eta, m)}`
}

export function JobsPanel() {
  const all = useStudio((s) => s.jobs)
  // A download refused for want of the account is not the answer once it is connected.
  const hidden = useStudio((s) => s.hiddenRefusals)
  const jobs = hidden.length ? all.filter((j) => !hidden.includes(j.id)) : all
  const ready = new Set(jobs.filter(prepared).map((j) => j.subject ?? j.label)).size
  const m = useT()
  const cancel = async (id: string) => {
    try {
      await api.post(`/api/jobs/${encodeURIComponent(id)}/cancel`)
    } catch (e) {
      useStudio.getState().showToast(plainError(e, words()))
    }
  }
  if (jobs.length === 0)
    return (
      <EmptyState icon="jobs" text={m.jobs.empty} />
    )
  return (
    <>
    <ul className="rows">
      {[...jobs].reverse().filter((j) => !prepared(j)).map((j) => (
        <li key={j.id} data-testid="job-row" className={`row job-row job-${j.state}`}>
          {/* Line 1: the name (one line, cut; the full name on hover) and its state. */}
          <span className="job-head">
            <span className="job-name" title={jobLine(j, m)}>
              {jobLine(j, m)}
            </span>
            <span className={`job-state state-${j.state}`}>{stateWord(j.state, m)}</span>
          </span>
          {/* Line 2: progress, time left and Cancel. */}
          {(j.state === 'running' || j.state === 'queued') && (
            <span className="job-bar">
              <progress value={j.progress} max={1} />
              <span className="muted">
                {formats().percent(j.progress * 100)}{timeLeft(j, m)}
              </span>
              <button onClick={() => void cancel(j.id)}>{m.jobs.cancel}</button>
            </span>
          )}
          {renderedFile(j) && (
            <span className="job-file">
              <span className="muted" title={renderedFile(j)!}>
                {renderedFile(j)}
              </span>
              {canReveal() && <button onClick={() => void reveal(renderedFile(j)!).then((ok) => ok || useStudio.getState().showToast(m.jobs.showInFolderFailed))}>{m.jobs.showInFolder}</button>}
            </span>
          )}
          {chainOf(j)?.steps && (
            <ol className="chain-steps">
              {chainOf(j)!.steps!.map((st, k) => {
                const sub = st.state === 'running' && st.jobId ? jobs.find((x) => x.id === st.jobId) : undefined
                return (
                  <li key={k} data-testid="chain-step" className={`chain-step step-${st.state}`}>
                    {[toolWord(st.tool, m), stepWord(st.state, m), ...(sub ? [formats().percent(sub.progress * 100)] : [])].join(' · ')}
                  </li>
                )
              })}
            </ol>
          )}
          {(j.error || j.state === 'failed') && (j.error && j.errorCode ? <Refusal code={j.errorCode} message={j.error} url={j.errorUrl} name={j.subject} /> : <JobFailure job={j} />)}
        </li>
      ))}
      {ready > 0 && (
        <li data-testid="job-row" className="row job-row job-done job-prepared">
          <span className="job-head">
            {/* "Prepared" already says done: no state word after it. */}
            <span className="job-name">{m.jobs.prepared(ready)}</span>
          </span>
        </li>
      )}
    </ul>
    </>
  )
}
