// After the install of a model nobody ran on this kind of PC (the core's `canTry`): whether to test it here, and, when
// that did not work, the agent to mend it. The questions of a session: the model library has the same two buttons.
import { useState } from 'react'
import { api } from '../api'
import { knownCause, plainError } from '../errors'
import { useT, type Messages } from '../i18n'
import { useStudio, type Job } from '../store'
import { Leave } from '../ui/Leave'
import { NoticeCard } from '../ui/NoticeCard'

/** Tests installed model `id` once; how it went comes with the job. */
export const testModel = (id: string, m: Messages): Promise<void> =>
  api
    .post<Job>(`/api/models/${encodeURIComponent(id)}/try`, {})
    .then((j) => useStudio.setState((s) => ({ jobs: s.jobs.some((x) => x.id === j.id) ? s.jobs : [...s.jobs, j] })))
    .catch((e: unknown) => useStudio.getState().showToast(plainError(e, m)))

/** Asks the agent to make `name` work here, with what its test said. */
export const fixModel = (name: string, why: string, m: Messages): void => useStudio.getState().askAgent(m.collection.fixText(name, why))

type Open = { job: string; name: string; id: string; why: string | null }

/** What is open after `jobs`: a model to be tested (`why` null), or one whose test failed. */
function openOf(jobs: Job[]): Open[] {
  const open = new Map<string, Open>()
  for (const j of jobs) {
    const name = j.subject ?? ''
    if (j.kind === 'install-model' && j.state === 'done') {
      const r = j.result as { model?: string; canTry?: boolean } | null
      if (r?.canTry && r.model) open.set(name, { job: j.id, name, id: r.model, why: null })
      else open.delete(name)
    } else if (j.kind === 'try-model') {
      const of = open.get(name)
      if (j.state === 'failed') open.set(name, { job: j.id, name, id: of?.id ?? '', why: j.error ?? '' })
      else open.delete(name)
    } else if (j.kind === 'generate' && j.state === 'done') {
      // It has made something: it works.
      for (const n of open.keys()) if (j.label.startsWith(`${n}:`)) open.delete(n)
    }
  }
  return [...open.values()]
}

export function FirstTry() {
  const m = useT()
  const c = m.collection
  const jobs = useStudio((s) => s.jobs)
  /** The jobs whose question was answered. */
  const [answered, setAnswered] = useState<string[]>([])
  const list = openOf(jobs).filter((o) => !answered.includes(o.job))
  if (!list.length) return <Leave>{null}</Leave>
  const answer = (o: Open, what?: () => void) => {
    setAnswered((a) => [...a, o.job])
    what?.()
  }
  return (
    <Leave>
      <div className="notice-group">
        {list.map((o) =>
          o.why === null ? (
            <NoticeCard
              key={o.job}
              label={c.testing}
              tone="ask"
              text={c.testAsk(o.name)}
              actions={
                <>
                  <button type="button" className="primary" onClick={() => answer(o, () => void testModel(o.id, m))}>
                    {c.test}
                  </button>
                  <button type="button" onClick={() => answer(o)}>
                    {c.notNow}
                  </button>
                </>
              }
            />
          ) : (
            <NoticeCard
              key={o.job}
              label={c.testing}
              tone="error"
              text={[c.testFailed(o.name), knownCause(o.why, m)].filter(Boolean).join(' ')}
              actions={
                <>
                  <button type="button" className="primary" onClick={() => answer(o, () => fixModel(o.name, o.why ?? '', m))}>
                    {c.fix}
                  </button>
                  <button type="button" onClick={() => answer(o)}>
                    {c.close}
                  </button>
                </>
              }
            >
              {o.why ? <code className="technical">{o.why}</code> : undefined}
            </NoticeCard>
          ),
        )}
      </div>
    </Leave>
  )
}
