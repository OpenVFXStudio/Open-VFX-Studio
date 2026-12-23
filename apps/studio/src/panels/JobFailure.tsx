// Why a job failed, in the Jobs panel: one plain sentence, what to do next, and the core's own text
// behind Details, in a small box to scroll or copy. Never the log itself in the row.
import { useState } from 'react'
import { startAction } from '../actions'
import { knownCause } from '../errors'
import { openModelIn } from '../recipes'
import { openLibrary } from '../workspace/state'
import { openAddonStore } from './ModelStore'
import { useT, type Messages } from '../i18n'
import { formats } from '../i18n/format'
import type { Job } from '../store'
import { outcome } from '../track/follow'
import { reframed } from '../track/reframe'
import { Reason } from '../ui/Reason'

/** Text of a program, not a sentence for the person: ffmpeg's and Python's output, a crash, or simply too much of it. */
const isLog = (text: string): boolean => text.length > 200 || /\n|exited with|encoding failed|panicked|Traceback|0x[0-9a-f]{6}/i.test(text)

/** What to say of a failed job, and the log that belongs behind Details (null: the sentence is all there is). `retry`: its
 *  Retry button is shown, so the sentence does not end in "try again". */
export function jobFailure(j: Pick<Job, 'kind' | 'error' | 'errorCode' | 'state' | 'result'>, m: Messages, retry: boolean): { say: string; log: string | null } {
  if (j.kind === 'follow') return { say: outcome({ ...j, state: 'failed' })!, log: j.error }
  if (j.kind === 'reframe') return { say: reframed({ ...j, state: 'failed' })!.say, log: j.error }
  const text = j.error?.trim() ?? ''
  const cause = knownCause(text, m, retry)
  if (cause) return { say: formats().sentences([j.kind === 'render' && m.jobs.exportFailed, cause]), log: text }
  if (text && !isLog(text)) return { say: text, log: null }
  const failed = j.kind === 'render' ? m.jobs.exportFailed : m.jobs.failed
  return { say: formats().sentences([failed, !retry && m.jobs.failedAgain]), log: text || null }
}

/** The same in one line, for the form the job was started from (its button is there). */
export function JobWhy({ job }: { job: Pick<Job, 'kind' | 'error' | 'errorCode' | 'state' | 'result'> }) {
  const { say, log } = jobFailure(job, useT(), true)
  return <Reason said={say} technical={log} />
}

/** Where a failed job is started again: its form as it was left (an export's keeps the size and quality chosen last), or
 *  the model library at what was to be installed. Null: nowhere here (an agent asked for it, or it has no form). */
export function tryAgain(j: Job): (() => void) | null {
  if (j.kind === 'render') return () => void startAction('render')
  if (j.kind === 'install-model') return () => openModelIn(j.subject ?? '')
  if (j.kind === 'install-addon') return () => openAddonStore({ view: 'addons' })
  return (j.kind === 'generate' || j.kind === 'pipeline') && !j.by ? () => openLibrary('generate') : null
}

export function JobFailure({ job }: { job: Job }) {
  const m = useT()
  const [open, setOpen] = useState(false)
  const [copied, setCopied] = useState(false)
  const again = tryAgain(job)
  const { say, log } = jobFailure(job, m, again !== null)
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(log ?? '')
      setCopied(true)
    } catch {
      // Not allowed here: the text in the box can still be chosen.
    }
  }
  return (
    <div className="job-failure">
      <span className="note error">{say}</span>
      {(again || log !== null) && (
        <span className="job-failure-actions">
          {again && (
            <button type="button" onClick={again}>
              {m.jobs.tryAgain}
            </button>
          )}
          {log !== null && (
            <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}>
              {m.errors.details}
            </button>
          )}
          {open && log !== null && (
            <button type="button" onClick={() => void copy()}>
              {copied ? m.jobs.copied : m.jobs.copy}
            </button>
          )}
        </span>
      )}
      {open && log !== null && (
        <code className="technical" tabIndex={0} aria-label={m.errors.details}>
          {log}
        </code>
      )}
    </div>
  )
}
