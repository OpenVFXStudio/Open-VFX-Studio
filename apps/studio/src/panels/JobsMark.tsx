// What the rail's Jobs button shows of the work without being opened: a line that fills with the running job, how many
// run and wait, and a red dot after one failed until the panel was open (DESIGN.md of Open-VFX-Studio-dev, §0).
import { useT } from '../i18n'
import { railState, useJobMarks, useJobs } from './jobParts'
import '../styles/jobs.css'

const useRailState = () => railState(useJobs(), useJobMarks())

export function useJobsCalled(): string {
  const m = useT()
  const { running, waiting, failed } = useRailState()
  return m.jobs.called(running, waiting, failed)
}

export function JobsMark() {
  const { running, waiting, at, failed } = useRailState()
  const n = running + waiting
  return (
    <>
      {n > 0 && <b className="jobs-count">{n > 99 ? '99+' : n}</b>}
      {failed && <i className="jobs-failed" />}
      {at !== null && (
        <i className="jobs-line">
          <i style={{ width: `${Math.round(at * 100)}%` }} />
        </i>
      )}
    </>
  )
}
