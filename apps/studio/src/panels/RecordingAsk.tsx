// An agent asks to record (spec: recording, consent): the recording bar (always on top) asks, and the studio shows the
// same question in its notice strip under the title bar, with the amber edge of a question (DESIGN.md §5): who, what,
// the agent's note, Allow / Don't allow. Only the user answers, through the desktop shell (it holds the recorder's
// key); whichever answer comes first counts, and the core's `recording` event then takes the strip away.
import { useState } from 'react'
import { t as words, useT } from '../i18n'
import { formats } from '../i18n/format'
import { plainError } from '../errors'
import { answerAsk } from '../recording'
import { studioRecorder } from '../desktop'
import { what } from '../recorder/RecorderBar'
import { useStudio } from '../store'
import { actorName } from './HistoryPanel'
import { Leave } from '../ui/Leave'
import { NoticeCard } from '../ui/NoticeCard'

export function RecordingAsk() {
  const v = useStudio((s) => s.recording)
  const m = useT()
  const [answering, setAnswering] = useState<string | null>(null)
  if (!v || v.phase !== 'asking' || !studioRecorder()) return <Leave>{null}</Leave>

  const answer = async (allow: boolean) => {
    setAnswering(v.id)
    try {
      await answerAsk(v.id, allow)
    } catch (e) {
      useStudio.getState().showToast(plainError(e, words()))
    } finally {
      setAnswering(null)
    }
  }
  const busy = answering === v.id
  const line = m.record.asks(actorName(v.by, m), formats().list(what(v, m.recording)))

  return (
    <Leave>
      <NoticeCard
        label={m.recording.bar}
        tone="ask"
        text={
          <>
            <span className="rec-dot rec-dot-agent" aria-hidden="true" /> {line}
            {v.note ? ` ${v.note}` : ''}
          </>
        }
        actions={
          <>
            <button type="button" disabled={busy} onClick={() => void answer(false)}>
              {m.recording.dontAllow}
            </button>
            <button type="button" className="primary" disabled={busy} onClick={() => void answer(true)}>
              {m.recording.allow}
            </button>
          </>
        }
      />
    </Leave>
  )
}
