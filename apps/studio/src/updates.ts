// In-app updates in the studio (spec: 2026-12-08-in-app-updates-design.md): it follows the shell's updater, tells the
// outcome of a check the user asked for, installs on the user's word (asking first while work runs), and after an
// update shows what's new once and opens the project that was open.
import { perform } from './actions'
import { updatesBridge, type UpdateState } from './desktop'
import { t } from './i18n'
import { useStudio } from './store'
import { askConfirm } from './ui/ConfirmDialog'

/** Lines the asked check ends with; anything else (checking) waits for the next state. */
function outcome(s: UpdateState): string | null {
  const m = t().updates
  switch (s.kind) {
    case 'upToDate':
      return m.upToDate
    case 'downloading':
      return m.downloading(s.version)
    case 'ready':
      return m.readyToast(s.version)
    case 'error':
      return m.failed(s.message)
    default:
      return null
  }
}

/** Starts following the shell's updater (once the studio has loaded). Returns a function that stops. */
export function watchUpdates(): () => void {
  const b = updatesBridge()
  if (!b) return () => {}
  const info = b.get()
  if (info) {
    useStudio.setState({ update: info.state, whatsNew: info.whatsNew })
    // The project the user had open when they updated (only when none is open yet).
    if (info.reopen && !useStudio.getState().project) void perform('open', [info.reopen])
  }
  return b.onState((s) => {
    const st = useStudio.getState()
    useStudio.setState({ update: s })
    if (st.updateAsked) {
      const line = outcome(s)
      if (line) {
        useStudio.setState({ updateAsked: false })
        st.showToast(line)
      }
    }
  })
}

/** Help › Check for updates. */
export function checkForUpdates(): void {
  const b = updatesBridge()
  const st = useStudio.getState()
  if (!b || st.update.kind === 'off') {
    st.showToast(t().updates.devOnly)
    return
  }
  if (st.update.kind === 'ready') {
    st.showToast(t().updates.readyToast(st.update.version))
    return
  }
  useStudio.setState({ updateAsked: true })
  b.check()
}

/** Work an update would stop: a render, an install or another job, or the agent at work. */
function busy(): boolean {
  const s = useStudio.getState()
  const jobs = s.jobs.some((j) => (j.state === 'running' || j.state === 'queued') && j.kind !== 'thumbnail' && j.kind !== 'waveform')
  return jobs || s.chat.status.state === 'working' || s.agentWork.editing.length > 0
}

/** Restart to update: asks first when work would be stopped; the open project opens again after the update. */
export async function installUpdate(): Promise<void> {
  const b = updatesBridge()
  if (!b) return
  if (busy()) {
    const m = t().updates
    if (!(await askConfirm(m.busyAsk, m.updateNow))) return
  }
  b.install(useStudio.getState().dir ?? null)
}

export function closeWhatsNew(): void {
  updatesBridge()?.seenWhatsNew()
  useStudio.setState({ whatsNew: null })
}
