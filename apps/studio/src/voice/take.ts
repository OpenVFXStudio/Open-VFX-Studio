// Starting and stopping a voice recorded while the timeline plays, and the microphone it is recorded with (kept apart from
// the Record dialog's: a mic chosen here must not join the next screen recording).
import { api } from '../api'
import { plainError } from '../errors'
import { t } from '../i18n'
import { readKept, writeKept } from '../kept'
import { canRecord, isBusy, loadChoices, startRecording } from '../recording'
import { useStudio } from '../store'
import { voiceTake } from './taking'

const KEY = 'ovs.voiceMic'
export type VoiceMic = { id: string; name?: string }

/** The kept microphone, else the Record dialog's, else the default one. */
export function voiceMic(): VoiceMic {
  try {
    const o = JSON.parse(readKept(KEY) || 'null') as { id?: unknown; name?: unknown } | null
    if (typeof o?.id === 'string' && o.id) return { id: o.id, ...(typeof o.name === 'string' && o.name ? { name: o.name } : {}) }
  } catch {
    // unreadable: as if none was kept
  }
  const c = loadChoices()
  return c.mic ? { id: c.mic, ...(c.names?.mic ? { name: c.names.mic } : {}) } : { id: 'default' }
}
export const keepVoiceMic = (m: VoiceMic): void => writeKept(KEY, JSON.stringify(m))

/** A voice can begin now: a project with a timeline, and nothing being recorded. */
export const canVoice = (s: ReturnType<typeof useStudio.getState>): boolean => canRecord() && s.project !== null && s.currentSequence !== null && !s.controlEdit && !isBusy(s.recording?.phase)

/** Ends the voice being recorded: true when there is one. */
export function stopVoice(): boolean {
  const s = useStudio.getState()
  const v = voiceTake(s)
  if (!v) return false
  // Stopped elsewhere a moment before: then there is nothing left to stop.
  void api.post(`/api/recordings/${encodeURIComponent(v.id)}/stop`, {}).catch((e) => voiceTake(useStudio.getState())?.id === v.id && s.showToast(plainError(e, t())))
  return true
}

/** Counts down and records from the playhead; ends the one that runs. */
export async function toggleVoice(): Promise<void> {
  if (stopVoice()) return
  const s = useStudio.getState()
  if (!canVoice(s)) return
  try {
    await startRecording({ screen: 'none', systemSound: false, webcam: null, mic: voiceMic().id, timeline: true }, { at: s.playhead })
  } catch (e) {
    s.showToast(plainError(e, t()))
  }
}
