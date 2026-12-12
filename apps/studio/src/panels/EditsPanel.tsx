// Your comments on the preview. There is no Send button: the agent reads the open ones (waiting, or taken by a turn and
// not done yet) itself, with your next message in the Agent tab.
import { useT } from '../i18n'
import { useStudio, type StudioComment } from '../store'
import { EmptyState } from './EmptyState'

/** Comments the agent still has to do: open, or with the agent and not done yet. */
export const openComments = (comments: StudioComment[]): number => comments.filter((c) => c.status === 'pending' || c.status === 'sent').length

export function EditsPanel() {
  const comments = useStudio((s) => s.comments)
  const sequence = useStudio((s) => s.currentSequence)
  const fps = useStudio((s) => s.project?.fps ?? 30)
  const m = useT()

  const mine = comments.filter((c) => c.sequence === sequence).sort((a, b) => a.at - b.at)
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
      {mine.length === 0 && <EmptyState icon="comment" text={m.comments.empty} />}
      <ul className="rows">
        {mine.map((c) => (
          <li key={c.id} data-testid="edit-row" className={`row status-${c.status}`} onClick={() => useStudio.getState().setPlayhead(c.at)}>
            <span className="row-head">
              <span className={`pill pill-${c.status}`}>{m.comments.status[c.status]}</span>
              <span className="timecode">{m.preview.timecode(c.at, fps)}</span>
            </span>
            <span className="row-text">{c.text || m.comments.markOnly}</span>
            {c.status === 'resolved' && c.resolution && <span className="note">{c.resolution}</span>}
          </li>
        ))}
      </ul>
    </div>
  )
}
