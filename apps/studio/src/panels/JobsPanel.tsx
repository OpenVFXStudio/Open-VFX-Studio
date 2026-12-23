// The Jobs panel: everything OVS works on, whoever asked for it, in three parts: now, waiting (in the order it starts, to
// be changed) and done (newest first). Which job stands where: jobParts.ts.
import { useEffect, type ReactNode } from 'react'
import { agentName } from '../agents'
import { api } from '../api'
import { plainError } from '../errors'
import { canReveal, reveal } from '../desktop'
import { t as words, useT, type Messages } from '../i18n'
import { formats } from '../i18n/format'
import { showInMedia } from '../mediaLibrary'
import { MOVE } from '../modelsFolder'
import { useStudio, type Job } from '../store'
import { takenOff } from '../takenOff'
import { Refusal } from './AccountSettings'
import { EmptyState } from './EmptyState'
import { JobFailure } from './JobFailure'
import { beforeWhich, chainOf, GPU_LANE, markJobs, outcome, partsOf, quieterBy, railState, useJobMarks, useJobs } from './jobParts'
import { Thumb } from './MediaPanel'
import '../styles/jobs.css'

export const fmtEta = (s: number, m: Messages): string => (s >= 90 ? m.jobs.minutesLeft(Math.round(s / 60)) : m.jobs.secondsLeft(Math.round(s)))
const toolWord = (tool: string, m: Messages): string => (Object.hasOwn(m.chat.ovsTool, tool) ? m.chat.ovsTool[tool as keyof Messages['chat']['ovsTool']] : tool)
const stepWord = (state: string, m: Messages): string => (Object.hasOwn(m.jobs.step, state) ? m.jobs.step[state as keyof Messages['jobs']['step']] : state)

/** The job's line in the user's language (its kind and subject), else the core's English label. */
export const jobLine = (j: Job, m: Messages): string => {
  // An add-on install with no name says its id (the core's label ends with it).
  const subject = j.subject ?? (j.kind === 'install-addon' && j.label.startsWith('Install add-on ') ? j.label.slice('Install add-on '.length) : undefined)
  // A pipeline job that runs a technique says so (the core's label starts "Technique: ").
  const kind = j.kind === 'pipeline' && j.label.startsWith('Technique: ') ? 'technique' : j.kind
  if (kind === MOVE && subject !== undefined) return m.storage.job(subject)
  return subject !== undefined && Object.hasOwn(m.jobs.kinds, kind) ? m.jobs.kinds[kind as keyof Messages['jobs']['kinds']](subject) : j.label
}

/** The agent that asked, as its app is called; null when it was the person. */
const askedBy = (j: Job, m: Messages): string | null => (j.by ? agentName(j.by, m) : null)

/** "42s left"; a chain's own estimate says "about" when part of it is a guess. */
const timeLeft = (j: Job, m: Messages): string | null => {
  const c = chainOf(j)
  const eta = c ? (c.etaSec ?? null) : j.etaSec
  if (eta == null) return null
  return c?.guess ? m.jobs.about(eta) : fmtEta(eta, m)
}

/** "40% · 42s left". */
export const howFar = (j: Job, m: Messages): string => [formats().percent(j.progress * 100), timeLeft(j, m)].filter(Boolean).join(' · ')

const post = async (j: Job, what: 'cancel' | 'move', body?: unknown): Promise<void> => {
  try {
    await api.post(`/api/jobs/${encodeURIComponent(j.id)}/${what}`, body)
  } catch (e) {
    useStudio.getState().showToast(plainError(e, words()))
  }
}
const showFile = async (file: string): Promise<void> => {
  if (!(await reveal(file))) useStudio.getState().showToast(words().jobs.showInFolderFailed)
}

/** What a row's buttons draw, on a 24 px grid. */
const ICON = { up: 'M6 14.5l6-6 6 6', down: 'M6 9.5l6 6 6-6', cancel: 'M7 7l10 10M17 7L7 17', folder: 'M3.5 7A1.5 1.5 0 0 1 5 5.5h4l2 2h8A1.5 1.5 0 0 1 20.5 9v8a1.5 1.5 0 0 1-1.5 1.5H5A1.5 1.5 0 0 1 3.5 17z', media: 'M4 5h16v14H4zM8 5v14M16 5v14M4 12h16' }
/** A button of a row: `says` is its tooltip, `called` its name (which job it is about). `off`: greyed, and the focus stays. */
function Act({ icon, says, called, off, onClick }: { icon: keyof typeof ICON; says: string; called: string; off?: boolean; onClick: () => void }) {
  return (
    <button type="button" className="icon" aria-label={called} title={says} aria-disabled={off} onClick={() => off || onClick()}>
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d={ICON[icon]} />
      </svg>
    </button>
  )
}

/** A row: its name, what can be done to it at the end of the same line, and what is known of it under that. */
function Row({ job, n, acts, children }: { job: Job; n?: number; acts?: ReactNode; children?: ReactNode }) {
  const m = useT()
  const line = jobLine(job, m)
  return (
    <li data-testid="job-row" className={`job-row job-${job.state}`}>
      <span className="job-head">
        {n !== undefined && <span className="job-number">{n}</span>}
        <span className="job-name" title={line}>
          {line}
        </span>
        {acts}
      </span>
      {children}
    </li>
  )
}
const Notes = ({ of }: { of: (string | null)[] }) => {
  const said = of.filter((x) => x !== null)
  return said.length ? <span className="job-notes">{said.join(' · ')}</span> : null
}

function Cancel({ job }: { job: Job }) {
  const m = useT()
  return <Act icon="cancel" says={m.jobs.cancel} called={m.jobs.cancelOf(jobLine(job, m))} onClick={() => void post(job, 'cancel')} />
}

function Steps({ job, jobs }: { job: Job; jobs: Job[] }) {
  const m = useT()
  const steps = chainOf(job)?.steps
  if (!steps) return null
  return (
    <ol className="chain-steps">
      {steps.map((st, k) => {
        const sub = st.state === 'running' && st.jobId ? jobs.find((x) => x.id === st.jobId) : undefined
        return (
          <li key={k} data-testid="chain-step" className={`chain-step step-${st.state}`}>
            {[toolWord(st.tool, m), stepWord(st.state, m), ...(sub ? [formats().percent(sub.progress * 100)] : [])].join(' · ')}
          </li>
        )
      })}
    </ol>
  )
}

/** The small up and down of a waiting job (`k`th of `list`). At an end they stay, greyed, so the focus does too. */
function Moves({ list, k }: { list: Job[]; k: number }) {
  const m = useT()
  const job = list[k]!
  const name = jobLine(job, m)
  const move = (up: boolean) => void post(job, 'move', { before: beforeWhich(list, k, up) })
  return (
    <>
      <Act icon="up" says={m.jobs.upShort} called={m.jobs.up(name)} off={k === 0} onClick={() => move(true)} />
      <Act icon="down" says={m.jobs.downShort} called={m.jobs.down(name)} off={k === list.length - 1} onClick={() => move(false)} />
    </>
  )
}

function DoneRow({ job, jobs }: { job: Job; jobs: Job[] }) {
  const m = useT()
  const media = useStudio((s) => s.project?.assets)
  const { file, assets } = outcome(job, jobs)
  const made = assets.flatMap((id) => media?.[id] ?? [])
  const waitsIn = (job.result as { waitingFor?: unknown; waitingForName?: unknown } | null)?.waitingForName
  const quieter = quieterBy(job)
  const picture = made.find((a) => a.kind !== 'audio')
  const failed = job.state === 'failed'
  const show = (says: string) => `${says}: ${jobLine(job, m)}`
  return (
    <li data-testid="job-row" className={`job-row job-${job.state}`}>
      <span className="job-head">
        {picture && <Thumb asset={picture} />}
        <span className="job-said">
          <span className="job-name" title={file ?? jobLine(job, m)}>
            {jobLine(job, m)}
          </span>
          <Notes of={[askedBy(job, m), job.state === 'cancelled' ? m.jobs.cancelled : null, quieter === null ? null : m.jobs.quieter(quieter), typeof waitsIn === 'string' && waitsIn ? m.generate.keptInProject(waitsIn) : null, takenOff(job.result, m)]} />
        </span>
        {file && canReveal() ? (
          <Act icon="folder" says={m.jobs.showInFolder} called={show(m.jobs.showInFolder)} onClick={() => void showFile(file)} />
        ) : (
          made.length > 0 && <Act icon="media" says={m.jobs.showInMedia} called={show(m.jobs.showInMedia)} onClick={() => showInMedia(made.map((a) => a.id))} />
        )}
      </span>
      {failed && <Steps job={job} jobs={jobs} />}
      {failed && (job.error && job.errorCode ? <Refusal code={job.errorCode} message={job.error} url={job.errorUrl} name={job.subject} /> : <JobFailure job={job} />)}
    </li>
  )
}

export function JobsPanel() {
  const m = useT()
  const jobs = useJobs()
  const marks = useJobMarks()
  const { now, waiting, done, readying } = partsOf(jobs, marks.cleared)
  // Open: what failed has been seen.
  const { failed } = railState(jobs, marks)
  useEffect(() => {
    if (failed) markJobs('seen')
  }, [failed])
  if (now.length + waiting.length + done.length + readying === 0) return <EmptyState icon="jobs" text={m.jobs.empty} />
  return (
    <div className="jobs">
      {now.length > 0 && (
        <section aria-labelledby="jobs-now">
          <h3 id="jobs-now">{m.jobs.parts.now}</h3>
          <ul>
            {now.map((j) => (
              <Row key={j.id} job={j} acts={<Cancel job={j} />}>
                <progress value={j.progress} max={1} aria-label={jobLine(j, m)} />
                <Notes of={[howFar(j, m), askedBy(j, m)]} />
                <Steps job={j} jobs={jobs} />
              </Row>
            ))}
          </ul>
        </section>
      )}
      {waiting.length > 0 && (
        <section aria-labelledby="jobs-waiting">
          <h3 id="jobs-waiting">{m.jobs.parts.waiting}</h3>
          {waiting.map(({ lane, jobs: list }) => (
            <ol key={lane} aria-label={waiting.length > 1 ? laneName(lane, m) : undefined}>
              {waiting.length > 1 && <li className="job-lane">{laneName(lane, m)}</li>}
              {list.map((j, k) => (
                <Row
                  key={j.id}
                  job={j}
                  n={k + 1}
                  acts={
                    <>
                      {lane === GPU_LANE && list.length > 1 && <Moves list={list} k={k} />}
                      <Cancel job={j} />
                    </>
                  }
                >
                  <Notes of={[askedBy(j, m)]} />
                </Row>
              ))}
            </ol>
          ))}
        </section>
      )}
      {readying > 0 && <p className="jobs-readying">{m.jobs.readying(readying)}</p>}
      {done.length > 0 && (
        <section aria-labelledby="jobs-done">
          <header>
            <h3 id="jobs-done">{m.jobs.parts.done}</h3>
            <button type="button" onClick={() => markJobs('cleared')}>
              {m.jobs.clear}
            </button>
          </header>
          <ul>
            {done.map((j) => (
              <DoneRow key={j.id} job={j} jobs={jobs} />
            ))}
          </ul>
        </section>
      )}
    </div>
  )
}

const laneName = (lane: string, m: Messages): string => (Object.hasOwn(m.jobs.lanes, lane) ? m.jobs.lanes[lane as keyof Messages['jobs']['lanes']] : m.jobs.lanes.light)
