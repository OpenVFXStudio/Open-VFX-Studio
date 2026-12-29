import { useEffect, useReducer, useRef, useState } from 'react'
// The window: the title bar, the notices, then the editor's screen (workspace/Work.tsx) while a project is open or the
// home screen, the agent's orb over both, and the dialogs.
import { perform, startAction } from '../actions'
import { technicalOf } from '../errors'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { openStyle } from '../styles'
import { AppMark } from './AppMark'
import { AgentDock } from './AgentDock'
import { MenuBar } from './MenuBar'
import { PathPrompt } from './PathPrompt'
import { FirstTry } from './FirstTry'
import { ModelApprovals } from './ModelApprovals'
import { ModelsNotice } from './ModelsNotice'
import { ModelUpdates } from './ModelUpdates'
import { RecoveryNotice } from './RecoveryNotice'
import { RecordingAsk } from './RecordingAsk'
import { ClosingAsk, ClosingNotice, ClosingStrip } from './ClosingAsk'
import { watchNotifications } from '../notify'
import { elapsedAt, formatElapsed } from '../recording'
import { UpdateNotice } from './UpdateNotice'
import { UsageMeters } from './UsageMeters'
import { WindowControls } from './WindowControls'
import { Work } from '../workspace/Work'
import '../styles/workspace.css'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { LicenceCheckDialog } from './LicenceCheckDialog'
import { ReadAsDialog } from '../subtitles/ReadAsDialog'
import { MakeAgainDialog } from './MakeAgainDialog'
import { NeedsModelCard } from '../needs/NeedsModel'
import { ExchangeDialog } from '../timeline/ExchangeDialog'
import { PasteDialog } from '../timeline/PasteDialog'
import { SaveStrip } from './SaveStrip'
import { SaveLookDialog } from './SaveLookDialog'
import { SaveStyleDialog } from './SaveStyleDialog'
import { SaveTechniqueDialog } from './SaveTechniqueDialog'
import { Home } from '../home/Home'
import { stands } from '../home/opening'
import { Leave } from '../ui/Leave'
import { withKeyOf } from '../timeline/commands'
import { useToastTime } from '../ui/toastTime'

export function ProjectBar() {
  const project = useStudio((s) => s.project)
  const dir = useStudio((s) => s.dir)
  const dev = useStudio((s) => s.developer?.on)
  // While the typed-path prompt asks where to render, its own Render video is the one (never two side by side).
  const renderAsked = useStudio((s) => s.pathPrompt === 'render')
  const m = useT()
  useEffect(() => {
    void useStudio.getState().loadDeveloper()
  }, [])
  return (
    <header data-testid="project-bar" className="project-bar">
      {/* The menus; the project in the middle; what this PC is using, Export and the window buttons. */}
      <div className="bar-start">
        <span className="brand">
          <AppMark tile={!project} />
          {!project && <span className="wordmark">{m.app.name}</span>}
          {dev && (
            <span className="dev-badge" title={m.settings.developerOnBadge}>
              DEV
            </span>
          )}
        </span>
        <MenuBar />
      </div>
      <div className="bar-middle">
        {project && (
          <span className="project-name" title={dir ?? ''}>
            {project.name}
          </span>
        )}
        {project && <Saved />}
        <RecordingTimer />
      </div>
      <div className="bar-end">
        {project && <UsageMeters />}
        {project && !renderAsked && (
          <button data-testid="btn-render" className="primary" onClick={() => void startAction('render')}>
            {m.bar.renderVideo}
          </button>
        )}
        {project && <PathPrompt />}
        <WindowControls />
      </div>
    </header>
  )
}

/** Whether every edit has reached the project's folder (each is saved a moment after it is made). */
function Saved() {
  const m = useT()
  const saving = useStudio((s) => s.saving || s.unsaved)
  const failed = useStudio((s) => s.saveProblem !== null)
  return <span className={failed ? 'project-saved failed' : 'project-saved'}>{failed ? m.saves.notSaved : saving ? m.workspace.saving : m.workspace.saved}</span>
}

/** The title bar's red "Recording 03:12" while a recording runs or is paused (the recording bar has the controls). */
function RecordingTimer() {
  const v = useStudio((s) => s.recording)
  const m = useT()
  const live = v?.phase === 'recording' || v?.phase === 'paused'
  const [, tick] = useReducer((x: number) => x + 1, 0)
  useEffect(() => {
    if (v?.phase !== 'recording') return
    const id = setInterval(tick, 1000)
    return () => clearInterval(id)
  }, [v?.phase])
  if (!v || !live) return null
  return (
    <span className={`title-rec${v.phase === 'paused' ? ' paused' : ''}`} role="timer" aria-live="off">
      <span className={`rec-dot${v.phase === 'paused' ? ' rec-dot-paused' : ' rec-dot-live'}`} aria-hidden="true" />
      {m.record.titleBar(formatElapsed(elapsedAt(v, Date.now())))}
    </span>
  )
}

/** The toast: a click puts it away; one that only says something went wrong has Details (the technical text); one about a style an agent changed has Open (Settings › Styles at it); one about a
 *  recording waiting for its project has Open (that project); one about tracks that held a ripple up can leave
 *  them out of it and close the gap; one after which something can be done next has that. */
export function Toast() {
  const toast = useStudio((s) => s.toast)
  const style = useStudio((s) => s.toastAbout?.style)
  const project = useStudio((s) => s.toastAbout?.open)
  const leaveOut = useStudio((s) => s.toastAbout?.leaveOut)
  const by = useStudio((s) => s.toastAbout?.by)
  const offer = useStudio((s) => s.toastAbout?.offer)
  const dismiss = useStudio((s) => s.dismissToast)
  const m = useT()
  const technical = toast ? technicalOf(toast) : null
  // The toast whose Details are open (another one starts closed).
  const [opened, setOpened] = useState<string | null>(null)
  const details = technical !== null && opened === toast
  const box = useRef<HTMLDivElement>(null)
  useToastTime(box)
  useEffect(() => {
    if (!toast) setOpened(null)
  }, [toast])
  return (
    <Leave>
      {toast && (
        <div ref={box} role="alert" data-testid="toast" className={style || project || leaveOut || offer || technical ? 'toast with-action' : 'toast'} onClick={dismiss}>
          <span>
            {toast}
            {details && (
              // Its text can be chosen and copied, so a click here does not put the toast away.
              <code className="technical" onClick={(e) => e.stopPropagation()}>
                {technical}
              </code>
            )}
          </span>
          {technical !== null && !details && (
            <button
              type="button"
              className="toast-action"
              onClick={(e) => {
                e.stopPropagation()
                setOpened(toast)
              }}
            >
              {m.errors.details}
            </button>
          )}
          {style && (
            <button type="button" className="toast-action" onClick={() => openStyle(style.id)}>
              {m.styles.toastOpen}
            </button>
          )}
          {leaveOut && (
            <button
              type="button"
              className="toast-action"
              onClick={(e) => {
                // It may have something to say in the place of this toast.
                e.stopPropagation()
                dismiss()
                leaveOut()
              }}
            >
              {by ? withKeyOf(m.timeline.leaveOut, by) : m.timeline.leaveOut}
            </button>
          )}
          {offer && (
            <button
              type="button"
              className="toast-action"
              onClick={(e) => {
                e.stopPropagation()
                dismiss()
                offer.run()
              }}
            >
              {offer.label}
            </button>
          )}
          {project && (
            <button type="button" className="toast-action" onClick={() => void perform('open', [project.dir])}>
              {m.record.openItsProject}
            </button>
          )}
        </div>
      )}
    </Leave>
  )
}

/** What waits for the user's answer and is not tied to a panel (work a crash left, a new version, an agent asking to
 *  install a model or to record): full-width cards stacked at the top, one under another, over the editor, so nothing moves when one comes or
 *  goes (DESIGN.md §5). */
function Notices() {
  return (
    <div className="notices">
      <ClosingNotice />
      <RecoveryNotice />
      <ModelsNotice />
      <UpdateNotice />
      <ModelUpdates />
      <ModelApprovals />
      <FirstTry />
      <RecordingAsk />
    </div>
  )
}

export function Layout() {
  const open = useStudio((s) => s.project !== null)
  useEffect(() => watchNotifications(), [])
  useEffect(() => {
    if (open) stands('editor')
  }, [open])
  if (!open)
    return (
      <div className="studio">
        <ProjectBar />
        <ClosingStrip />
        <Notices />
        <Home />
        <AgentDock />
        <ClosingAsk />
        <ConfirmDialog />
        <LicenceCheckDialog />
        <ReadAsDialog />
        <Toast />
      </div>
    )
  return (
    <div className="studio editor">
      <ProjectBar />
      <SaveStrip />
      <ClosingStrip />
      <Notices />
      <Work />
      <AgentDock />
      <SaveLookDialog />
      <SaveTechniqueDialog />
      <SaveStyleDialog />
      <ClosingAsk />
        <ConfirmDialog />
        <LicenceCheckDialog />
        <ReadAsDialog />
      <MakeAgainDialog />
      <NeedsModelCard />
      <PasteDialog />
      <ExchangeDialog />
      <Toast />
    </div>
  )
}
