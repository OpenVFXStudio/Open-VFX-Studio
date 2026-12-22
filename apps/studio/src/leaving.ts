// Leaving the open project (another is opened or made, or it is closed): one question, before anything is lost or
// stopped, that names all of it. A recording that is recording is not in it: it goes on, into its own project.
import { api } from './api'
import { t } from './i18n'
import { formats } from './i18n/format'
import { jobLine } from './panels/JobsPanel'
import { isBusy } from './recording'
import { agentBusy, useStudio, type Job } from './store'
import { askConfirm } from './ui/ConfirmDialog'

/** Jobs that are not the open project's (the core's `APP_WIDE_JOBS`): they go on whatever is open. */
const APP_WIDE_JOBS = ['install', 'install-model', 'install-addon', 'install-scene-package', 'agent-model', 'move-models']
/** Jobs that put what they made on the open project when they end: with another one open it is lost. An export writes
 *  its file, and a generation waits for its project. */
const LOST_JOBS = ['chain', 'vfx-mask', 'vfx-remove', 'control-make', 'control-remake', 'control-pose', 'control-reference', 'steady', 'follow', 'clean-sound']
const live = (j: Job): boolean => j.state === 'queued' || j.state === 'running'

/** The open project's jobs that run or wait. */
export const projectJobs = (): Job[] => useStudio.getState().jobs.filter((j) => live(j) && !APP_WIDE_JOBS.includes(j.kind))

/** At most three names, then how many more. */
export const named = (jobs: readonly Job[]): [string, number] => [formats().list(jobs.slice(0, 3).map((j) => jobLine(j, t()))), Math.max(0, jobs.length - 3)]

/** Asks when leaving the open project loses or stops something. True: go on (the agent has been stopped where the core
 *  does not do it by itself). */
export async function mayLeave(to: 'open' | 'create' | 'close'): Promise<boolean> {
  const st = useStudio.getState()
  const m = t()
  const phase = st.recording?.phase
  if (isBusy(phase) && phase !== 'recording' && phase !== 'paused') {
    st.showToast(m.menu.closeRecording)
    return false
  }
  // The core refuses to close while the project's jobs run, and says which.
  if (to === 'close' && projectJobs().length) return true
  const chat = st.chat.status.state === 'working' || st.chat.status.queued > 0
  const jobs = st.project ? projectJobs().filter((j) => LOST_JOBS.includes(j.kind)) : []
  const w = m.leaving
  const lost = [...(st.controlEdit?.dirty ? [w.pose] : []), ...(jobs.length ? [w.jobs(...named(jobs))] : [])]
  const all = [...lost, ...(chat || (st.project && agentBusy(st)) ? [w.agent] : [])]
  if (all.length && !(await askConfirm(formats().sentences(all), w.go[to], undefined, lost.length > 0))) return false
  // Another project ends the turn of the one before; the agent of the welcome screen would go on in it.
  if (chat && (to === 'close' || !st.project)) await api.post('/api/chat/stop').catch(() => undefined)
  return true
}
