// After a crash: what it left (GET /api/recovery) and one click to pick each piece up. Shown under the title bar on
// the welcome screen and in a project; nothing when a crash left nothing. Edits themselves are never lost (they are
// saved as they happen), so this is about renders, agent runs, recordings that never finished, the crash report, and a
// project file that a power cut damaged and the core put back.
import { useEffect, useState } from 'react'
import { api } from '../api'
import { plainError, Said } from '../errors'
import { canReveal, reveal } from '../desktop'
import { t, useT } from '../i18n'
import { formats } from '../i18n/format'
import { HUMAN, useStudio } from '../store'
import { askConfirm } from '../ui/ConfirmDialog'
import { Leave } from '../ui/Leave'
import { NoticeCard } from '../ui/NoticeCard'
import { openLibrary } from '../workspace/state'

type Crash = { id: string; kind: string; message: string; at: string; file: string }
type Render = { jobId: string; outFile: string; progress: number }
type Run = { id: string; description: string; steps: string[] }
/** A recording of the open project that never finished (`id`: its folder; `startedAt`: epoch ms). */
type Recording = { id: string; dir: string; startedAt: number; sources: string[]; bytes: number }
/** A project file that was damaged and put back as the project opened (`kept`: the damaged one, beside it), or the list
 *  of a save that was cut off and could not be finished (`asItIs`). */
type Restored = { file: string; kept: string; to: 'lastSave' | 'lastOpened' | 'asItIs' }
type Recovery = { crashes: Crash[]; renders: Render[]; runs: Run[]; recordings: Recording[]; restored: Restored[] }

const fileName = (p: string) => p.split(/[\\/]/).filter(Boolean).at(-1) ?? p

/** When a recording started, in the user's language and time zone. */
const startedWhen = (ms: number): string => formats().dateTime(ms)

export function RecoveryNotice() {
  const dir = useStudio((s) => s.dir)
  const [r, setR] = useState<Recovery | null>(null)
  const [hidden, setHidden] = useState(false)
  /** Rows whose action is on its way (placing a recording remuxes it first). */
  const [working, setWorking] = useState<string[]>([])
  const m = useT()
  /** A recording that failed now (e.g. its window crashed) may have left files: offer them at once. */
  const failed = useStudio((s) => (s.recording?.phase === 'failed' ? s.recording.id : null))

  // Read again when a project opens: its interrupted renders, runs and recordings are per project.
  useEffect(() => {
    if (failed) setHidden(false)
    let live = true
    api
      .get<Recovery>('/api/recovery')
      .then((v) => {
        if (live) setR({ crashes: v.crashes ?? [], renders: v.renders ?? [], runs: v.runs ?? [], recordings: v.recordings ?? [], restored: v.restored ?? [] })
      })
      .catch(() => undefined)
    return () => {
      live = false
    }
  }, [dir, failed])

  const rows = r ? r.renders.length + r.runs.length + r.recordings.length + r.restored.length : 0
  if (!r || hidden || (r.crashes.length === 0 && rows === 0)) return <Leave>{null}</Leave>

  const act = async (fn: () => Promise<unknown>, drop: (v: Recovery) => Recovery, row?: string) => {
    if (row) setWorking((w) => [...w, row])
    try {
      await fn()
      setR((v) => (v ? drop(v) : v))
    } catch (e) {
      useStudio.getState().showToast(plainError(e, t()))
    } finally {
      if (row) setWorking((w) => w.filter((x) => x !== row))
    }
  }
  const withoutRender = (id: string) => (v: Recovery) => ({ ...v, renders: v.renders.filter((x) => x.jobId !== id) })
  const withoutRun = (id: string) => (v: Recovery) => ({ ...v, runs: v.runs.filter((x) => x.id !== id) })
  const withoutRecording = (id: string) => (v: Recovery) => ({ ...v, recordings: v.recordings.filter((x) => x.id !== id) })
  const recordingPath = (id: string, what: 'place' | 'delete') => `/api/recovery/recordings/${encodeURIComponent(id)}/${what}`
  // On the sequence the studio shows (the core falls back to the one it was recorded for, then the main one).
  const placeOn = () => {
    const sequence = useStudio.getState().currentSequence
    return sequence ? { sequence } : {}
  }
  const deleteRecording = async (id: string) => {
    const words = t().recovery
    if (!(await askConfirm(words.deleteRecordingAsk, words.deleteRecording, undefined, true))) return
    await act(() => api.post(recordingPath(id, 'delete')), withoutRecording(id), id)
  }
  const resumeAll = async () => {
    for (const x of r.renders) {
      await api.post(`/api/recovery/renders/${encodeURIComponent(x.jobId)}/resume`)
      setR((v) => (v ? withoutRender(x.jobId)(v) : v))
    }
    openLibrary('jobs')
  }
  const dismiss = async () => {
    setHidden(true)
    await Promise.allSettled([
      ...r.crashes.map((c) => api.post(`/api/crashes/${encodeURIComponent(c.id)}/seen`)),
      ...(r.restored.length > 0 ? [api.post('/api/recovery/restored/seen')] : []),
    ])
  }
  const report = r.crashes[0]
  // One main button: the exports go on; without any, the recording is put in, when there is one.
  const oneRecording = r.renders.length === 0 && r.recordings.length === 1

  return (
    <Leave>
      <NoticeCard
        label={m.recovery.region}
        tone="error"
        text={<strong>{r.restored.some((x) => x.to !== 'asItIs') ? m.recovery.restored : r.restored.length > 0 ? m.recovery.cutSave : report ? m.recovery.crashed : m.recovery.unfinished}</strong>}
        defaultOpen={rows > 0}
        actions={
          <>
            {report && canReveal() && (
              <button type="button" onClick={() => void reveal(report.file)}>
                {m.recovery.showReport}
              </button>
            )}
            <button type="button" onClick={() => void dismiss()}>
              {m.recovery.dismiss}
            </button>
          </>
        }
      >
        {rows > 0 ? (
          <ul>
            {r.restored.map((x) => (
              <li key={x.kept}>
                <span>{x.to === 'asItIs' ? m.recovery.cutSaveCheck : (x.to === 'lastSave' ? m.recovery.restoredLastSave : m.recovery.restoredLastOpened)(fileName(x.file))}</span>
                {x.to !== 'asItIs' && canReveal() && (
                  <button type="button" onClick={() => void reveal(x.kept)}>
                    {m.recovery.showDamaged}
                  </button>
                )}
              </li>
            ))}
            {/* The queue as it was: all of it goes on in its order. */}
            {r.renders.length > 1 && (
              <li>
                <span>{m.recovery.queueLeft(r.renders.length)}</span>
                <button type="button" className="primary" disabled={working.includes('queue')} onClick={() => void act(resumeAll, (v) => v, 'queue')}>
                  {m.recovery.resumeAll}
                </button>
              </li>
            )}
            {r.renders.map((x) => (
              <li key={x.jobId}>
                <span>{x.progress > 0 ? m.recovery.renderStopped(fileName(x.outFile), Math.round(x.progress * 100)) : m.recovery.renderNotStarted(fileName(x.outFile))}</span>
                <button
                  type="button"
                  className={r.renders.length > 1 ? undefined : 'primary'}
                  disabled={working.includes('queue')}
                  onClick={() =>
                    void act(async () => {
                      await api.post(`/api/recovery/renders/${encodeURIComponent(x.jobId)}/resume`)
                      openLibrary('jobs')
                    }, withoutRender(x.jobId))
                  }
                >
                  {m.recovery.resume}
                </button>
                <button type="button" onClick={() => void act(() => api.post(`/api/recovery/renders/${encodeURIComponent(x.jobId)}/dismiss`), withoutRender(x.jobId))}>
                  {m.recovery.forget}
                </button>
              </li>
            ))}
            {r.runs.map((x) =>
              // Interrupted before its first change: nothing to keep or undo, only to let go of.
              x.steps.length === 0 ? (
                <li key={x.id}>
                  <span>{m.recovery.runNothingDone(x.description)}</span>
                  <button type="button" onClick={() => void act(() => api.post(`/api/runs/${encodeURIComponent(x.id)}/end`), withoutRun(x.id))}>
                    {m.recovery.dismiss}
                  </button>
                </li>
              ) : (
              <li key={x.id}>
                <span>{m.recovery.runInterrupted(x.description, x.steps.length)}</span>
                <button type="button" onClick={() => void act(() => api.post(`/api/runs/${encodeURIComponent(x.id)}/end`), withoutRun(x.id))}>
                  {m.recovery.keep}
                </button>
                <button
                  type="button"
                  onClick={() =>
                    void act(async () => {
                      const u = await api.post<{ conflicts?: string[] }>('/api/undo', { runId: x.id, actor: HUMAN })
                      // Nothing is undone when some of its changes were edited since: the History tab lets the user choose.
                      if (u?.conflicts?.length) throw new Said(t().recovery.undoConflict)
                      await api.post(`/api/runs/${encodeURIComponent(x.id)}/end`)
                    }, withoutRun(x.id))
                  }
                >
                  {m.recovery.undo}
                </button>
              </li>
              ),
            )}
            {r.recordings.map((x) => (
              <li key={`rec-${x.id}`}>
                <span>{m.recovery.recordingStopped(startedWhen(x.startedAt))}</span>
                <button
                  type="button"
                  className={oneRecording ? 'primary' : undefined}
                  disabled={working.includes(x.id)}
                  onClick={() => void act(() => api.post(recordingPath(x.id, 'place'), placeOn()), withoutRecording(x.id), x.id)}
                >
                  {m.recovery.placeRecording}
                </button>
                <button type="button" disabled={working.includes(x.id)} onClick={() => void deleteRecording(x.id)}>
                  {m.recovery.deleteRecording}
                </button>
              </li>
            ))}
          </ul>
        ) : undefined}
      </NoticeCard>
    </Leave>
  )
}
