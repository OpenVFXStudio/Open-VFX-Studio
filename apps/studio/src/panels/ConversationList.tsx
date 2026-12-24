// The agent window's list of conversations (spec: 2026-12-08-agent-conversations-design.md): the open project's (or the
// welcome screen's), newest used first. Picking one opens it; each can be deleted (after a confirm).
import { PROGRAM_NAME, type ProgramAgent } from '../chat'
import type { KeyboardEvent } from 'react'
import { deleteConversation, openConversation } from '../conversations'
import type { Messages } from '../i18n/en'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { useStudio } from '../store'
import { EmptyState } from './EmptyState'

/** "Just now", "5 min ago", "2 h ago", "Yesterday", then the date. */
export function relativeWhen(iso: string, now: Date, m: Messages): string {
  const t = new Date(iso)
  if (Number.isNaN(t.getTime())) return ''
  const s = Math.max(0, (now.getTime() - t.getTime()) / 1000)
  if (s < 60) return m.conversations.when.now
  if (s < 3600) return m.conversations.when.minutes(Math.floor(s / 60))
  if (s < 86_400) return m.conversations.when.hours(Math.floor(s / 3600))
  if (s < 2 * 86_400) return m.conversations.when.yesterday
  return formats().date(t, 'short')
}

/** Agent names are names, never translated (DESIGN.md §2). */
export const agentLabel = (agent: string | null, m: Messages): string =>
  !agent ? '' : Object.hasOwn(PROGRAM_NAME, agent) ? PROGRAM_NAME[agent as ProgramAgent] : m.conversations.otherAgent

/** The core's title before any message is English: the studio says it in the user's language. */
const titleOf = (title: string, m: Messages) => (!title || title === 'New conversation' ? m.conversations.untitled : title)

export function ConversationList({ onDone }: { onDone: () => void }) {
  const m = useT()
  const { current, conversations } = useStudio((s) => s.conversations)
  const now = new Date()
  const back = (e: KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.stopPropagation()
      onDone()
    }
  }
  return (
    <div className="conversation-list scroll-area" onKeyDown={back}>
      {conversations.length === 0 && <EmptyState icon="comment" text={m.conversations.empty} />}
      {conversations.map((c) => {
        const title = titleOf(c.title, m)
        const meta = [agentLabel(c.agent, m), relativeWhen(c.updatedAt, now, m), m.conversations.messages(c.entries)].filter(Boolean).join(' · ')
        return (
          <div key={c.id} data-testid="conversation-row" className="conversation-row">
            <button
              type="button"
              data-testid="conversation-open"
              className="conversation-open"
              aria-current={c.id === current ? 'true' : undefined}
              title={c.id === current ? m.conversations.current : undefined}
              onClick={() => {
                void openConversation(c.id).then((ok) => ok && onDone())
              }}
            >
              <span className="conversation-title">{title}</span>
              <span className="conversation-meta">{meta}</span>
            </button>
            <button type="button" className="icon conversation-delete" aria-label={m.conversations.deleteOne(title)} title={m.conversations.delete} onClick={() => void deleteConversation(c.id)}>
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M5 7h14M10 7V5h4v2M7 7l1 12h8l1-12" />
              </svg>
            </button>
          </div>
        )
      })}
    </div>
  )
}
