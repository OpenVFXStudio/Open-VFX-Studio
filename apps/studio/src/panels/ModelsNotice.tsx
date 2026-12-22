// The models' drive is not there, or a move left something to decide: one line at the top (DESIGN.md §5 Notices). The
// same choices stand in Settings › Models.
import { useState } from 'react'
import { useT } from '../i18n'
import { backToUsual, deleteLeft, goOn, keepOld, lookAgain, movingJob, sizeOf, useModelsFolder, whyStopped } from '../modelsFolder'
import { useStudio } from '../store'
import { Leave } from '../ui/Leave'
import { NoticeCard } from '../ui/NoticeCard'

export function ModelsNotice() {
  const all = useT()
  const m = all.storage
  const v = useModelsFolder()
  const moving = useStudio((s) => movingJob(s.jobs) !== undefined)
  /** What was put off: this state, not the next one. */
  const [later, setLater] = useState<string | null>(null)
  // What a move left on a drive that is not connected can wait: Settings › Models says it.
  const state = !v || moving || v.moving ? null : !v.there ? 'away' : v.left && v.left.there !== false ? v.left.state : null
  if (!v || !state || later === state) return <Leave>{null}</Leave>
  const left = v.left
  const putOff = (
    <button type="button" onClick={() => setLater(state)}>
      {m.later}
    </button>
  )
  return (
    <Leave>
      {state === 'away' || !left ? (
        <NoticeCard
          label={m.region}
          tone="ask"
          text={<strong>{v.folder ? m.away : m.lost}</strong>}
          actions={
            <>
              {putOff}
              <button type="button" onClick={() => void backToUsual()}>
                {m.useUsual}
              </button>
              <button type="button" className="primary" onClick={() => void lookAgain()}>
                {m.lookAgain}
              </button>
            </>
          }
        >
          {v.folder ? <p>{m.awayWhere(v.folder)}</p> : undefined}
        </NoticeCard>
      ) : state === 'old' ? (
        <NoticeCard
          label={m.region}
          tone="ask"
          text={<strong>{m.moved(sizeOf(left.bytes))}</strong>}
          actions={
            <>
              {putOff}
              <button type="button" onClick={keepOld}>
                {m.keepOld}
              </button>
              <button type="button" onClick={() => void deleteLeft(left)}>
                {m.deleteOld}
              </button>
            </>
          }
        />
      ) : (
        <NoticeCard
          label={m.region}
          tone="ask"
          text={
            <>
              <strong>{m.stopped}</strong> {whyStopped(left, all)}
            </>
          }
          actions={
            <>
              {putOff}
              <button type="button" onClick={() => void deleteLeft(left)}>
                {m.deleteCopy}
              </button>
              <button type="button" className="primary" onClick={() => void goOn(left)}>
                {m.goOn}
              </button>
            </>
          }
        />
      )}
    </Leave>
  )
}
