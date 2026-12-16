import { useEffect, useLayoutEffect, useReducer, useRef } from 'react'
// Studio layout (stable test ids):
//   preview-panel (top-left), side-panel (the right side, full height: Media / Generate / VFX / Comments / History / Jobs),
//   timeline-panel (under the preview only).
//   With no project open: the welcome screen instead.
import { perform, startAction } from '../actions'
import { useT } from '../i18n'
import { useStudio, type SideTab } from '../store'
import { openStyle } from '../styles'
import { Preview } from '../preview/Preview'
import { Timeline } from '../timeline/Timeline'
import { AgentWorkBar } from './AgentWorkBar'
import { AppMark } from './AppMark'
import { AgentDock } from './AgentDock'
import { EditsPanel } from './EditsPanel'
import { GlassLens } from './GlassLens'
import { GeneratePanel } from './GeneratePanel'
import { HistoryPanel } from './HistoryPanel'
import { JobsPanel } from './JobsPanel'
import { MediaPanel } from './MediaPanel'
import { MenuBar } from './MenuBar'
import { PathPrompt } from './PathPrompt'
import { ModelApprovals } from './ModelApprovals'
import { RecoveryNotice } from './RecoveryNotice'
import { RecordingAsk } from './RecordingAsk'
import { elapsedAt, formatElapsed } from '../recording'
import { UpdateNotice } from './UpdateNotice'
import { UsageMeters } from './UsageMeters'
import { VfxPanel } from './VfxPanel'
import { WindowControls } from './WindowControls'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import { LicenceCheckDialog } from './LicenceCheckDialog'
import { MakeAgainDialog } from './MakeAgainDialog'
import { SaveLookDialog } from './SaveLookDialog'
import { SaveStyleDialog } from './SaveStyleDialog'
import { SaveTechniqueDialog } from './SaveTechniqueDialog'
import { Welcome } from './Welcome'
import { Leave } from '../ui/Leave'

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
      {/* Left, what this PC is using (midway between the project name and Render video), right. */}
      <div className="bar-start">
        <span className="brand">
          <AppMark />
          <span className="wordmark">{m.app.name}</span>
          {dev && (
            <span className="dev-badge" title={m.settings.developerOnBadge}>
              DEV
            </span>
          )}
        </span>
        <MenuBar />
        {project && (
          <span className="project-name" title={dir ?? ''}>
            {project.name}
          </span>
        )}
        <RecordingTimer />
      </div>
      {project && <UsageMeters />}
      <div className="bar-end">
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

const TABS: { id: SideTab; label: keyof ReturnType<typeof useT>['tabs'] }[] = [
  { id: 'media', label: 'media' },
  { id: 'generate', label: 'generate' },
  { id: 'vfx', label: 'vfx' },
  { id: 'edits', label: 'comments' },
  { id: 'history', label: 'history' },
  { id: 'jobs', label: 'jobs' },
]

/** The glass highlight under the chosen tab: placed from the tab's box, it slides when the choice changes. */
function useTabThumb(tab: SideTab) {
  const list = useRef<HTMLDivElement>(null)
  const thumb = useRef<HTMLSpanElement>(null)
  useLayoutEffect(() => {
    const place = () => {
      const on = list.current?.querySelector<HTMLElement>('[role=tab][aria-selected=true]')
      if (!on || !thumb.current) return
      thumb.current.style.setProperty('--x', `${on.offsetLeft}px`)
      thumb.current.style.setProperty('--w', `${on.offsetWidth}px`)
    }
    place()
    const ro = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(place)
    if (list.current) ro?.observe(list.current)
    return () => ro?.disconnect()
  }, [tab])
  return { list, thumb }
}

function SidePanel() {
  const tab = useStudio((s) => s.tab)
  const setTab = useStudio((s) => s.setTab)
  const m = useT()
  const { list, thumb } = useTabThumb(tab)
  return (
    <aside data-testid="side-panel" className="panel side">
      <div role="tablist" className="tabs" ref={list}>
        <span className="tab-thumb" aria-hidden="true" ref={thumb} />
        {TABS.map((t) => (
          <button key={t.id} role="tab" aria-selected={tab === t.id} data-testid={`tab-${t.id}`} onClick={() => setTab(t.id)}>
            {m.tabs[t.label]}
          </button>
        ))}
      </div>
      <div key={tab} role="tabpanel" data-testid={`tab-panel-${tab}`} className="tab-body scroll-area">
        {tab === 'media' ? <MediaPanel /> : tab === 'generate' ? <GeneratePanel /> : tab === 'vfx' ? <VfxPanel /> : tab === 'edits' ? <EditsPanel /> : tab === 'history' ? <HistoryPanel /> : <JobsPanel />}
      </div>
    </aside>
  )
}

/** The toast: a click puts it away; one about a style an agent changed has Open (Settings › Styles at it); one about a
 *  recording waiting for its project has Open (that project). */
export function Toast() {
  const toast = useStudio((s) => s.toast)
  const style = useStudio((s) => s.toastAbout?.style)
  const project = useStudio((s) => s.toastAbout?.open)
  const dismiss = useStudio((s) => s.dismissToast)
  const m = useT()
  return (
    <Leave>
      {toast && (
        <div role="alert" data-testid="toast" className={style || project ? 'toast with-action' : 'toast'} onClick={dismiss}>
          <span>{toast}</span>
          {style && (
            <button type="button" className="toast-action" onClick={() => openStyle(style.id)}>
              {m.styles.toastOpen}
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
 *  install a model or to record): cards stacked at the top right, over the editor, so nothing moves when one comes or
 *  goes (DESIGN.md §5). */
function Notices({ belowTabs = false }: { belowTabs?: boolean }) {
  return (
    // In the editor they start under the side panel's tabs, so the tabs stay in sight.
    <div className={belowTabs ? 'notices below-tabs' : 'notices'}>
      <RecoveryNotice />
      <UpdateNotice />
      <ModelApprovals />
      <RecordingAsk />
    </div>
  )
}

export function Layout() {
  // While the agent works, the picture frame shows its tally (see .agent-working in styles.css).
  const working = useStudio((s) => s.chat.status.state === 'working')
  const open = useStudio((s) => s.project !== null)
  if (!open)
    return (
      <div className="studio">
        <GlassLens />
        <ProjectBar />
        <Notices />
        <Welcome />
        <AgentDock />
        <ConfirmDialog />
        <LicenceCheckDialog />
        <Toast />
      </div>
    )
  return (
    <div className="studio">
      <GlassLens />
      <ProjectBar />
      <Notices belowTabs />
      <main className="grid">
        <section data-testid="preview-panel" className={`panel preview${working ? ' agent-working' : ''}`}>
          <Preview />
        </section>
        <SidePanel />
        <section data-testid="timeline-panel" className="panel timeline">
          <AgentWorkBar />
          <Timeline />
        </section>
      </main>
      <AgentDock />
      <SaveLookDialog />
      <SaveTechniqueDialog />
      <SaveStyleDialog />
        <ConfirmDialog />
        <LicenceCheckDialog />
      <MakeAgainDialog />
      <Toast />
    </div>
  )
}
