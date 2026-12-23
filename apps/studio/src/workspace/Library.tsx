// The library, on the left: a rail with a button per section, and the open section beside it. In a narrow window
// (state.ts, NARROW) only the rail stays, and a section opens over the viewer. The sections come from panels.tsx.
import { useEffect, useRef } from 'react'
import { useT } from '../i18n'
import { useStudio } from '../store'
import { LIBRARY } from './panels'
import { shownIn, type LibrarySection } from './registry'
import { useNarrow } from './useNarrow'
import { openLibrary, useWorkspace } from './state'
import { useOrbRoom } from './orbRoom'

export const LIBRARY_ID = 'library-panel'

/** The sections there are now; the list is made again only when one comes or goes. */
export function useSections(): LibrarySection[] {
  const ids = useStudio((s) => shownIn(LIBRARY, s).map((t) => t.id).join(' ')).split(' ')
  return LIBRARY.filter((t) => ids.includes(t.id))
}
/** The section shown: the one asked for, else the first (a section that is not there any more). */
export function useSection(): LibrarySection | undefined {
  const sections = useSections()
  const tab = useStudio((s) => s.tab)
  return sections.find((t) => t.id === tab) ?? sections[0]
}
/** Whether the library is open: beside its rail, or over the viewer in a narrow window. */
export function useLibraryOpen(): { open: boolean; narrow: boolean } {
  const narrow = useNarrow()
  const open = useWorkspace((s) => (narrow ? s.libraryOver : s.libraryOpen))
  return { open, narrow }
}
const shut = (narrow: boolean) => {
  const w = useWorkspace.getState()
  if (narrow) w.setLibraryOver(false)
  else w.setLibraryOpen(false)
}

/** `tellsState`: the section's own name for it (always the same for one section, so its hooks keep their order). */
const useName = (t: LibrarySection): string => {
  const m = useT()
  return t.useCalled ? t.useCalled() : t.name(m)
}
function RailButton({ t }: { t: LibrarySection }) {
  const m = useT()
  const section = useSection()
  const { open, narrow } = useLibraryOpen()
  const called = useName(t)
  const on = open && section?.id === t.id
  const Mark = t.mark
  return (
    <button type="button" role="tab" aria-selected={on} aria-controls={LIBRARY_ID} data-testid={`tab-${t.id}`} aria-label={called} title={called} onClick={() => (on ? shut(narrow) : openLibrary(t.id))}>
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d={t.icon} />
      </svg>
      <span>{(t.short ?? t.name)(m)}</span>
      {Mark && <Mark />}
    </button>
  )
}

export function Rail() {
  const m = useT()
  const sections = useSections()
  return (
    <nav className="panel rail" data-testid="rail" data-panel="rail" aria-label={m.workspace.library}>
      <div role="tablist" aria-orientation="vertical" aria-label={m.workspace.library}>
        <div role="presentation" className="rail-sections">
          {sections.filter((t) => t.rail === undefined).map((t) => <RailButton key={t.id} t={t} />)}
        </div>
        {sections.filter((t) => t.rail === 'end').map((t) => <RailButton key={t.id} t={t} />)}
      </div>
    </nav>
  )
}

export function Library() {
  const m = useT()
  const section = useSection()
  const { open, narrow } = useLibraryOpen()
  const body = useOrbRoom<HTMLDivElement>('scroll', section?.id)
  // Where Back goes from History: the last section with a button of its own.
  const last = useRef('media')
  useEffect(() => {
    if (section && section.rail !== false) last.current = section.id
  }, [section])
  // Over the viewer: a press on the viewer or Escape shuts it. What is dragged from it to the timeline keeps it open.
  // Escape with nothing focused, or on the rail, comes here before the timeline (it would clear the selection): what lies
  // on top goes first. A dialog's, a menu's and the agent window's Escape is theirs; elsewhere it is what has the focus's.
  useEffect(() => {
    if (!open || !narrow) return
    const onDown = (e: Event) => {
      if (e.target instanceof Element && e.target.closest('.panel.preview')) shut(true)
    }
    const onKey = (e: KeyboardEvent) => {
      const at = e.target instanceof Element ? e.target : document.body
      if (e.key !== 'Escape' || e.defaultPrevented || (at !== document.body && !at.closest('.rail')) || document.querySelector('[aria-modal="true"], [role="menu"], .agent-window')) return
      e.preventDefault()
      e.stopPropagation()
      shut(true)
    }
    window.addEventListener('pointerdown', onDown)
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('pointerdown', onDown)
      window.removeEventListener('keydown', onKey, true)
    }
  }, [open, narrow])
  if (!open || !section) return null
  const Shown = section.component
  const Head = section.head
  const name = section.name(m)
  return (
    <aside
      id={LIBRARY_ID}
      data-testid="side-panel"
      data-panel="library"
      aria-label={name}
      className={`panel side library${narrow ? ' over' : ''}`}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || !narrow || e.defaultPrevented) return
        e.preventDefault()
        shut(true)
      }}
    >
      <header className="panel-head">
        {section.rail === false && (
          <button type="button" className="icon" aria-label={m.workspace.back} title={m.workspace.back} onClick={() => useStudio.getState().setTab(last.current)}>
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M14.5 6l-6 6 6 6" />
            </svg>
          </button>
        )}
        <h2>{name}</h2>
        {Head && <Head />}
        <button type="button" className="icon" aria-label={m.workspace.shutLibrary} title={m.workspace.shutLibrary} onClick={() => shut(narrow)}>
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M4 5h16v14H4zM9.5 5v14M16.5 9.5L14 12l2.5 2.5" />
          </svg>
        </button>
      </header>
      <div key={section.id} ref={body} role="tabpanel" aria-label={name} data-testid={`tab-panel-${section.id}`} className={section.fills ? 'tab-body fills' : 'tab-body scroll-area'}>
        <Shown />
      </div>
    </aside>
  )
}
