import { useEffect, useLayoutEffect, useReducer, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react'
// Studio layout (stable test ids):
//   preview-panel (top-left), side-column (the right side, full height): side-panel (Media / Generate / VFX / Comments /
//   History / Jobs) over properties-panel (the Properties section, its own card), timeline-panel (under the preview only).
//   With no project open: the welcome screen instead.
import { perform, startAction } from '../actions'
import { technicalOf } from '../errors'
import { useT } from '../i18n'
import { readKept, writeKept } from '../kept'
import { useStudio, type SideTab } from '../store'
import { openStyle } from '../styles'
import { Preview } from '../preview/Preview'
import { Timeline } from '../timeline/Timeline'
import { setTracks } from '../timeline/trackEdits'
import { CaptionsPanel } from '../words/CaptionsPanel'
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
import { PROPERTIES_ID, PropertiesCard } from './PropertiesCard'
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
import { SHOW_PROPERTIES } from './showProperties'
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
  { id: 'captions', label: 'captions' },
  { id: 'edits', label: 'comments' },
  { id: 'history', label: 'history' },
  { id: 'jobs', label: 'jobs' },
]

/** The glass highlight under the chosen tab: placed from the tab's box, it slides when the choice changes. `words`: the
 *  tabs' names, which change the boxes and not the list's. */
function useTabThumb(tab: SideTab, words: unknown) {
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
  }, [tab, words])
  return { list, thumb }
}

function SidePanel() {
  const tab = useStudio((s) => s.tab)
  const setTab = useStudio((s) => s.setTab)
  const m = useT()
  const { list, thumb } = useTabThumb(tab, m)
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
        {tab === 'media' ? <MediaPanel /> : tab === 'generate' ? <GeneratePanel /> : tab === 'captions' ? <CaptionsPanel /> : tab === 'vfx' ? <VfxPanel /> : tab === 'edits' ? <EditsPanel /> : tab === 'history' ? <HistoryPanel /> : <JobsPanel />}
      </div>
    </aside>
  )
}

const SHARE_KEY = 'ovs.properties.share'
const OPEN_KEY = 'ovs.properties.open'
/** The Properties card's share of the right column: its first size, its limits, one arrow key's step. */
const SHARE = { first: 0.5, min: 0.2, max: 0.8, step: 0.05 }
const clampShare = (v: number) => Math.round(Math.min(SHARE.max, Math.max(SHARE.min, v)) * 100) / 100
const keptShare = () => {
  const v = Number(readKept(SHARE_KEY) || NaN)
  return Number.isFinite(v) ? clampShare(v) : SHARE.first
}

/** The right column (DESIGN.md §4): the side panel's tabs over the Properties section, two cards with a gap between
 *  that resizes them (drag it, or the arrow keys on it; a double click gives back the first size). The Properties card
 *  folds to its header. Nothing here moves the preview or the timeline; the split and the fold are kept. */
function SideColumn() {
  const m = useT()
  const [share, setShare] = useState(keptShare)
  const [open, setOpen] = useState(() => readKept(OPEN_KEY) !== '0')
  const [resizing, setResizing] = useState(false)
  const column = useRef<HTMLDivElement>(null)
  const drag = useRef(false)
  const put = (v: number) => {
    const next = clampShare(v)
    setShare(next)
    writeKept(SHARE_KEY, String(next))
  }
  const fromPointer = (y: number) => {
    const r = column.current?.getBoundingClientRect()
    // The card's top follows the pointer, which holds the middle of the 8 px gap.
    if (r && r.height > 8) put((r.bottom - y - 4) / (r.height - 8))
  }
  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (!open || e.button !== 0) return
    drag.current = true
    e.currentTarget.setPointerCapture?.(e.pointerId)
    setResizing(true)
  }
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (drag.current) fromPointer(e.clientY)
  }
  const onPointerUp = (e: PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return
    fromPointer(e.clientY)
    drag.current = false
    setResizing(false)
  }
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (!open) return
    const d = e.key === 'ArrowUp' ? SHARE.step : e.key === 'ArrowDown' ? -SHARE.step : null
    if (d === null) return
    e.preventDefault()
    put(share + d)
  }
  const toggle = () => {
    writeKept(OPEN_KEY, open ? '0' : '1')
    setOpen(!open)
  }
  useEffect(() => {
    const show = () => setOpen(true)
    window.addEventListener(SHOW_PROPERTIES, show)
    return () => window.removeEventListener(SHOW_PROPERTIES, show)
  }, [])
  const cls = ['side-column', open ? '' : 'props-shut', resizing ? 'resizing' : ''].filter(Boolean).join(' ')
  return (
    <div data-testid="side-column" className={cls} ref={column} style={{ '--props-share': String(share) } as CSSProperties}>
      <SidePanel />
      <div
        role="separator"
        className="side-split"
        aria-orientation="horizontal"
        aria-label={m.properties.resize}
        aria-controls={PROPERTIES_ID}
        aria-valuemin={SHARE.min * 100}
        aria-valuemax={SHARE.max * 100}
        aria-valuenow={Math.round(share * 100)}
        aria-disabled={!open}
        tabIndex={open ? 0 : -1}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={() => {
          drag.current = false
          setResizing(false)
        }}
        onKeyDown={onKeyDown}
        onDoubleClick={() => open && put(SHARE.first)}
      />
      <PropertiesCard open={open} onToggle={toggle} />
    </div>
  )
}

const TIMELINE_KEY = 'ovs.timeline.share'
/** The timeline's share of the window's height: its first size and one arrow key's step; and the least height of the
 *  timeline and of the preview above it, in pixels (the same numbers as .grid's rows in styles.css). */
const TIMELINE = { first: 0.4, step: 0.04, min: 160, preview: 200 }

/** The gap between the preview and the timeline, which resizes them as the side column's does its cards: drag it, the
 *  arrow keys on it, or a double click for the first size. The share is kept. */
function TimelineSplit() {
  const m = useT()
  const split = useRef<HTMLDivElement>(null)
  const [share, setShare] = useState(() => {
    const v = Number(readKept(TIMELINE_KEY) || NaN)
    return v > 0 && v < 1 ? v : TIMELINE.first
  })
  const [resizing, setResizing] = useState(false)
  const drag = useRef(false)
  useLayoutEffect(() => split.current?.parentElement?.style.setProperty('--tl-share', String(share)), [share])
  /** The shares the window has room for now, and the one shown (a kept share may ask for more than there is). */
  const limits = () => {
    const H = window.innerHeight || 1
    const grid = split.current?.parentElement
    const pad = grid ? parseFloat(getComputedStyle(grid).paddingTop) + parseFloat(getComputedStyle(grid).paddingBottom) : 0
    const room = grid && grid.clientHeight ? grid.clientHeight - (pad || 0) - TIMELINE.preview - 8 : H
    const min = TIMELINE.min / H
    const max = Math.max(min, room / H)
    return { min, max, now: Math.min(max, Math.max(min, share)) }
  }
  const put = (v: number, keep = true) => {
    const { min, max } = limits()
    const next = Math.round(Math.min(max, Math.max(min, v)) * 1000) / 1000
    setShare(next)
    if (keep) writeKept(TIMELINE_KEY, String(next))
  }
  const fromPointer = (y: number, keep: boolean) => {
    const r = split.current?.parentElement?.getBoundingClientRect()
    // The timeline's top follows the pointer, which holds the middle of the 8 px gap; 8 px of padding under it.
    if (r) put((r.bottom - 8 - y - 4) / (window.innerHeight || 1), keep)
  }
  const stop = () => {
    drag.current = false
    setResizing(false)
  }
  const { min, max, now } = limits()
  return (
    <div
      ref={split}
      role="separator"
      className={resizing ? 'side-split timeline-split resizing' : 'side-split timeline-split'}
      data-testid="timeline-split"
      aria-orientation="horizontal"
      aria-label={m.timeline.resize}
      aria-controls="timeline-panel"
      aria-valuemin={Math.round(min * 100)}
      aria-valuemax={Math.round(max * 100)}
      aria-valuenow={Math.round(now * 100)}
      tabIndex={0}
      onPointerDown={(e) => {
        if (e.button !== 0) return
        drag.current = true
        e.currentTarget.setPointerCapture?.(e.pointerId)
        setResizing(true)
      }}
      onPointerMove={(e) => drag.current && fromPointer(e.clientY, false)}
      onPointerUp={(e) => {
        if (!drag.current) return
        fromPointer(e.clientY, true)
        stop()
      }}
      onPointerCancel={stop}
      onKeyDown={(e) => {
        const d = e.key === 'ArrowUp' ? TIMELINE.step : e.key === 'ArrowDown' ? -TIMELINE.step : null
        if (d === null) return
        e.preventDefault()
        put(limits().now + d)
      }}
      onDoubleClick={() => put(TIMELINE.first)}
    />
  )
}

/** The toast: a click puts it away; one that only says something went wrong has Details (the technical text); one about a style an agent changed has Open (Settings › Styles at it); one about a
 *  recording waiting for its project has Open (that project); one about a track that held a ripple up can turn that
 *  track's Follow cuts off. */
export function Toast() {
  const toast = useStudio((s) => s.toast)
  const style = useStudio((s) => s.toastAbout?.style)
  const project = useStudio((s) => s.toastAbout?.open)
  const follow = useStudio((s) => s.toastAbout?.follow)
  const dismiss = useStudio((s) => s.dismissToast)
  const m = useT()
  const technical = toast ? technicalOf(toast) : null
  // The toast whose Details are open (another one starts closed).
  const [opened, setOpened] = useState<string | null>(null)
  const details = technical !== null && opened === toast
  useEffect(() => {
    if (!toast) setOpened(null)
  }, [toast])
  return (
    <Leave>
      {toast && (
        <div role="alert" data-testid="toast" className={style || project || follow || technical ? 'toast with-action' : 'toast'} onClick={dismiss}>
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
          {follow && (
            <button type="button" className="toast-action" onClick={() => void useStudio.getState().applyLocal(setTracks(follow.sequence, [follow.track], { ripple: false }))}>
              {m.timeline.followOff}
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
      <Notices />
      <main className="grid">
        <section data-testid="preview-panel" className={`panel preview${working ? ' agent-working' : ''}`}>
          <Preview />
        </section>
        <SideColumn />
        <TimelineSplit />
        <section id="timeline-panel" data-testid="timeline-panel" className="panel timeline">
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
