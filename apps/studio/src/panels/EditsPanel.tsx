// Your comments on the preview. There is no Send button: the agent reads the open ones (waiting, or taken by a turn and
// not done yet) itself, with your next message in the Agent tab.
import { Fragment } from 'react'
import { useT } from '../i18n'
import { useStudio, type StudioComment } from '../store'
import { openTimeline, timelineName, timelinesOf } from '../timeline/timelines'
import { EmptyState } from './EmptyState'
import { timeCode } from '../timeline/time'

/** Comments the agent still has to do: open, or with the agent and not done yet. */
export const openComments = (comments: StudioComment[]): number => comments.filter((c) => c.status === 'pending' || c.status === 'sent').length

export function EditsPanel() {
  const comments = useStudio((s) => s.comments)
  const sequence = useStudio((s) => s.currentSequence)
  const project = useStudio((s) => s.project)
  const sequences = useStudio((s) => s.sequences)
  const fps = useStudio((s) => s.project?.fps ?? 30)
  const m = useT()

  // The open timeline's first, then the others' under their timeline's name.
  const all = timelinesOf({ project, sequences })
  const others = all.filter((q) => q.id !== sequence)
  const inOthers = (c: StudioComment) => others.some((q) => q.id === c.sequence)
  const byTime = (rows: StudioComment[]) => [...rows].sort((a, b) => a.at - b.at)
  const lists = [
    { q: null, rows: byTime(comments.filter((c) => !inOthers(c))) },
    ...others.map((q) => ({ q, rows: byTime(comments.filter((c) => c.sequence === q.id)) })),
  ].filter((l) => l.rows.length)
  const go = (c: StudioComment) => {
    openTimeline(c.sequence)
    useStudio.getState().setPlayhead(c.at)
  }
  const open = openComments(comments)

  return (
    <div className="comments">
      {open > 0 && (
        <div data-testid="edits-hint" className="comments-hint">
          <p>{m.comments.hint(open)}</p>
          <button type="button" onClick={() => useStudio.getState().setAgentOpen(true)}>
            {m.comments.openAgentTab}
          </button>
        </div>
      )}
      {lists.length === 0 && <EmptyState icon="comment" text={m.comments.empty} />}
      {lists.map(({ q, rows }) => (
      <Fragment key={q?.id ?? 'open'}>
      {q && <h3 className="comments-of">{timelineName(q, m)}</h3>}
      <ul className="rows">
        {rows.map((c) => (
          <li key={c.id} data-testid="edit-row" className={`row status-${c.status}`} onClick={() => go(c)}>
            <span className="row-head">
              <span className={`pill pill-${c.status}`}>{m.comments.status[c.status]}</span>
              <span className="timecode">{timeCode(c.at, fps)}</span>
            </span>
            <span className="row-text">{c.text || m.comments.markOnly}</span>
            {c.status === 'resolved' && c.resolution && <span className="note">{c.resolution}</span>}
          </li>
        ))}
      </ul>
      </Fragment>
      ))}
    </div>
  )
}
