// Says by itself that installed models have a newer version, what it changes, and takes it with one press (DESIGN.md §5
// Notices). Nothing is updated by itself: the same seed may give something else after it.
import { useEffect } from 'react'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { newsText, putOff, readUpdates, takeUpdate, toSay, updating, useModelUpdates, type ModelUpdate } from '../modelUpdates'
import { useStudio } from '../store'
import { Leave } from '../ui/Leave'
import { NoticeCard } from '../ui/NoticeCard'

/** The core asks the list as it starts: soon after, then now and again. */
const SOON_MS = [15_000, 60_000]
const EVERY_MS = 10 * 60_000

export function ModelUpdates() {
  const m = useT()
  const c = m.collection
  const lang = useStudio((s) => s.lang)
  const jobs = useStudio((s) => s.jobs)
  const { list, later } = useModelUpdates()
  // An install that ended may have been one of them, or a model that has one.
  const running = jobs.filter((j) => j.kind === 'install-model' && (j.state === 'queued' || j.state === 'running')).length
  useEffect(() => void readUpdates(), [running])
  useEffect(() => {
    const soon = SOON_MS.map((ms) => setTimeout(() => void readUpdates(), ms))
    const every = setInterval(() => void readUpdates(), EVERY_MS)
    return () => {
      soon.forEach(clearTimeout)
      clearInterval(every)
    }
  }, [])
  const say = toSay(list, later, Date.now()).filter((u) => !updating(jobs, u))
  const what = (u: ModelUpdate) => formats().sentences(u.news.map((n) => newsText(n, lang)))
  if (!say.length) return <Leave>{null}</Leave>
  const one = say.length === 1 ? say[0]! : null
  return (
    <Leave>
      <NoticeCard
        label={c.updates}
        tone="ask"
        className="model-updates"
        text={
          <>
            <strong>{one ? c.hasNew(one.name) : c.haveNew(say.length)}</strong> {one ? what(one) : formats().list(say.map((u) => u.name))}
          </>
        }
        actions={
          <>
            <button type="button" className="primary" onClick={() => say.forEach((u) => void takeUpdate(u))}>
              {one ? c.update : c.updateAll}
            </button>
            <button type="button" onClick={() => putOff(say)}>
              {c.notNow}
            </button>
          </>
        }
      >
        {one ? undefined : (
          <ul className="model-updates-list">
            {say.map((u) => (
              <li key={u.id}>
                <span>
                  <strong>{u.name}</strong> {what(u)}
                </span>
                <button type="button" onClick={() => void takeUpdate(u)}>
                  {c.update}
                </button>
              </li>
            ))}
          </ul>
        )}
      </NoticeCard>
    </Leave>
  )
}
