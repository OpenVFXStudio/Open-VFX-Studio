// On the picture while a voice is recorded: 3, 2, 1 in the middle, then a small bar at the bottom with the microphone's
// level, the time and Stop. The recorder's own bar stays away (recorder/client.ts).
import { useEffect, useReducer } from 'react'
import { useT } from '../i18n'
import { elapsedAt, formatElapsed } from '../recording'
import { useStudio } from '../store'
import { followVoice, useVoiceLive } from './live'
import { stopVoice } from './take'
import { voiceTake } from './taking'
import '../styles/voice.css'

export function VoiceOverPicture() {
  const id = useStudio((s) => voiceTake(s)?.id ?? null)
  useEffect(() => (id ? followVoice() : undefined), [id])
  return id ? <Bar /> : null
}

function Bar() {
  const m = useT()
  const v = useStudio((s) => voiceTake(s))
  const { count, level } = useVoiceLive()
  const [, tick] = useReducer((x: number) => x + 1, 0)
  useEffect(() => {
    const t = setInterval(tick, 250)
    return () => clearInterval(t)
  }, [])
  if (!v) return null
  const counting = v.phase === 'countdown'
  return (
    <>
      {counting && count ? (
        <span key={count} className="voice-count" aria-live="assertive">
          {count}
        </span>
      ) : null}
      <div role="group" aria-label={m.voice.record} className="voice-bar">
        <span className={counting ? 'rec-dot rec-dot-paused' : 'rec-dot rec-dot-live'} aria-hidden="true" />
        <span className="voice-time" role="timer" aria-live="off">
          {formatElapsed(counting ? 0 : elapsedAt(v, Date.now()))}
        </span>
        <span className="record-meter voice-level" role="meter" aria-label={m.recording.micLevel} aria-valuemin={0} aria-valuemax={1} aria-valuenow={Math.round(level * 100) / 100}>
          <span style={{ width: `${Math.round(level * 100)}%` }} />
        </span>
        <button type="button" className="primary" onClick={() => stopVoice()}>
          {m.recording.stop}
        </button>
      </div>
    </>
  )
}
