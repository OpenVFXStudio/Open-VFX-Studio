// The preview while a voice is recorded (spec: 2026-12-23-voice-while-watching): in the countdown it stands still on the
// frame the voice begins at, silent; when the core says that the microphone records, it plays from there at its own speed,
// past the end if need be, and tells the core when its clock began. After Stop it is back where the voice began, so that
// the next take of the same place is one press away.
import { useCallback, useEffect, useRef, type MutableRefObject } from 'react'
import { api } from '../api'
import { t } from '../i18n'
import { usePreviewPrefs } from '../preview/prefs'
import { useViewer } from '../preview/viewer'
import { failText } from '../recorder/RecorderBar'
import { useStudio } from '../store'
import { commandFor } from '../timeline/commands'
import { dialogOpen } from '../ui/dialogKeys'
import { stopVoice } from './take'
import { voiceTake } from './taking'

/** What plays outside the viewer (a file listened to in Media) would be heard by the microphone. */
function quietTheRest(): void {
  for (const el of document.querySelectorAll<HTMLMediaElement>('audio, video')) if (!el.muted && !el.closest('[data-testid="preview"]')) el.pause()
}

/** What a key means while a voice is recorded: `stop`, `hold` (nothing moves the playhead or cuts under the speaker), or
 *  null: it keeps its own meaning. */
export function voiceKey(e: KeyboardEvent): 'stop' | 'hold' | null {
  const el = e.target as HTMLElement | null
  if (el?.tagName === 'INPUT' || el?.tagName === 'TEXTAREA' || el?.tagName === 'SELECT' || el?.isContentEditable) return null
  if (e.key === ' ' || e.key === 'Escape') return 'stop'
  if (e.ctrlKey || e.metaKey || e.altKey) return null
  const c = commandFor(e)
  if (c?.id === 'recordVoice' || (c?.id === 'shuttle' && (e.key === 'k' || e.key === 'K' || e.code === 'KeyK'))) return 'stop'
  return c && c.group !== 'app' && c.group !== 'view' ? 'hold' : null
}

export function useVoiceTake({ rate, setRate, pos, fps }: { rate: number; setRate(v: number): void; /** The transport's place, with the fraction of a frame. */ pos: MutableRefObject<number>; fps: number }): { /** The transport's clock has just begun to run. */ began(): void } {
  const id = useStudio((s) => voiceTake(s)?.id ?? null)
  const records = useStudio((s) => voiceTake(s)?.phase === 'recording')
  const hasProject = useStudio((s) => s.project !== null)
  const said = useRef<string | null>(null)
  /** Where the playhead goes once the transport stands still. */
  const back = useRef<number | null>(null)
  const go = useCallback(
    (frame: number) => {
      pos.current = frame
      useStudio.setState({ playhead: frame })
    },
    [pos],
  )

  useEffect(() => {
    if (!id) return
    const s = useStudio.getState()
    const { voice, sequence } = voiceTake(s)!
    const seq = sequence && s.sequences.has(sequence) ? sequence : s.currentSequence
    setRate(0)
    usePreviewPrefs.setState({ hushed: true })
    quietTheRest()
    if (seq && seq !== s.currentSequence) s.showSequence(seq)
    go(voice.at)
    const onKey = (e: KeyboardEvent) => {
      // Full screen goes first, and the recording goes on.
      if (dialogOpen() || (e.key === 'Escape' && (e.defaultPrevented || useViewer.getState().full))) return
      const what = voiceKey(e)
      if (!what) return
      e.preventDefault()
      e.stopPropagation()
      if (what === 'stop' && !e.repeat) stopVoice()
    }
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('keydown', onKey, true)
      usePreviewPrefs.setState({ hushed: false })
      back.current = voice.at
      setRate(0)
      go(voice.at)
    }
  }, [id, setRate, go])

  // One more beat of the clock may have come before it stood still.
  useEffect(() => {
    if (rate !== 0 || back.current === null || id) return
    go(back.current)
    back.current = null
  }, [rate, id, go])

  useEffect(() => {
    if (!id || !records) return
    const { at, playedAt } = voiceTake(useStudio.getState())!.voice
    // The window was loaded again in the middle: on from where the voice is by now.
    if (playedAt !== undefined) pos.current = at + (Math.max(0, Date.now() - playedAt) / 1000) * fps
    setRate(1)
  }, [id, records, fps, setRate, pos])

  // The project went away under it: what was said until then is kept.
  useEffect(() => {
    if (id && !hasProject) stopVoice()
  }, [id, hasProject])

  // How it ended, when that was not as it should be.
  const recording = useStudio((s) => s.recording)
  const mine = useRef<string | null>(null)
  if (id) mine.current = id
  useEffect(() => {
    if (!recording || recording.id !== mine.current || (recording.phase !== 'failed' && recording.phase !== 'done')) return
    mine.current = null
    const say = useStudio.getState().showToast
    const early = (recording.result as { endedEarly?: unknown } | null)?.endedEarly
    if (recording.phase === 'done' && Array.isArray(early) && early.length) say(t().voice.micGone)
    // Called off in the countdown: nothing went wrong.
    if (recording.phase === 'failed' && recording.error && recording.error.code !== 'NothingRecorded') say(failText({ ...recording.error, device: 'mic' }, t()))
  }, [recording])

  return {
    began: useCallback(() => {
      const v = voiceTake(useStudio.getState())
      if (!v || v.phase !== 'recording' || v.voice.playedAt !== undefined || said.current === v.id) return
      said.current = v.id
      // Refused or lost: the clip then begins with its file.
      void api.post(`/api/recordings/${encodeURIComponent(v.id)}/played`, { at: Date.now() }).catch(() => undefined)
    }, []),
  }
}
