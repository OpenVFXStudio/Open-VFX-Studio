// Whether a voice is being recorded while this window's timeline plays (spec: 2026-12-23-voice-while-watching). The core's
// view is the only state, so one an agent started is the same as one the user did. Only in the desktop app, whose recorder
// window records it: a browser beside it neither plays nor locks. No imports of the store here (the store asks this).
import { studioRecorder } from '../desktop'
import type { RecordingView } from '../recorder/bridge'

export type Take = RecordingView & { voice: NonNullable<RecordingView['voice']> }

/** The voice being counted down to or recorded, or null. */
export const voiceTake = (s: { recording: RecordingView | null }): Take | null => {
  const v = s.recording
  return v?.voice && (v.phase === 'countdown' || v.phase === 'recording') && studioRecorder() ? (v as Take) : null
}
