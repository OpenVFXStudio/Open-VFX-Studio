// The countdown's number and the microphone's level, as the recorder window sends them (ten times a second).
import { create } from 'zustand'
import { studioRecorder } from '../desktop'

export const useVoiceLive = create<{ count: number | null; level: number }>(() => ({ count: null, level: 0 }))

/** Listens while a voice is counted down to or recorded. */
export function followVoice(): () => void {
  useVoiceLive.setState({ count: null, level: 0 })
  return studioRecorder()?.onLive?.((v) => useVoiceLive.setState(v)) ?? (() => undefined)
}
