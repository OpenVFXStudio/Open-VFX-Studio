// The editor's screen while a project is open: the rail and the library, the viewer, the inspector, and the timeline over
// the full width below, with the lines between them that resize them. Only the user changes a size.
import type { CSSProperties } from 'react'
import { useT } from '../i18n'
import { AgentWorkBar } from '../panels/AgentWorkBar'
import { Preview } from '../preview/Preview'
import { useStudio } from '../store'
import { Timeline } from '../timeline/Timeline'
import { Inspector, INSPECTOR_ID } from './Inspector'
import { Library, LIBRARY_ID, Rail, useLibraryOpen } from './Library'
import { Splitter } from './Splitter'
import { INSPECTOR_W, LIBRARY_W, TIMELINE_H, useWorkspace } from './state'
import { EndColumns, UnderTracks } from './TimelinePanels'
import { useNarrow } from './useNarrow'

const STEP = 16

export function Work() {
  const m = useT()
  // While the agent works, the picture frame shows its tally (see .agent-working in styles.css).
  const working = useStudio((s) => s.chat.status.state === 'working')
  const { libraryW, inspectorW, inspectorOpen, timelineShare } = useWorkspace()
  const { open: libraryOpen, narrow } = useLibraryOpen()
  useNarrow()
  const beside = libraryOpen && !narrow
  const set = useWorkspace.setState
  const kept = useWorkspace.getState
  const cls = ['grid', beside ? '' : 'no-library', inspectorOpen ? '' : 'no-inspector'].filter(Boolean).join(' ')
  return (
    <main className={cls} style={{ '--library-w': `${libraryW}px`, '--inspector-w': `${inspectorW}px`, '--tl-share': String(timelineShare) } as CSSProperties}>
      <Rail />
      <Library />
      {beside && (
        <Splitter
          label={m.workspace.resizeLibrary}
          controls={LIBRARY_ID}
          testId="library-split"
          panel="left"
          size={libraryW}
          range={LIBRARY_W}
          step={STEP}
          onSize={(v, done) => (done ? kept().setLibraryW(v) : set({ libraryW: Math.round(v) }))}
        />
      )}
      <section data-testid="preview-panel" className={`panel preview${working ? ' agent-working' : ''}`}>
        <Preview />
      </section>
      {inspectorOpen && (
        <Splitter
          label={m.workspace.resizeInspector}
          controls={INSPECTOR_ID}
          testId="inspector-split"
          panel="right"
          size={inspectorW}
          range={INSPECTOR_W}
          step={STEP}
          onSize={(v, done) => (done ? kept().setInspectorW(v) : set({ inspectorW: Math.round(v) }))}
        />
      )}
      <Inspector />
      <Splitter
        label={m.timeline.resize}
        controls="timeline-panel"
        testId="timeline-split"
        panel="below"
        size={timelineShare}
        range={timelineRange()}
        step={0.04}
        perPx={() => 1 / (window.innerHeight || 1)}
        onSize={(v, done) => (done ? kept().setTimelineShare(v) : set({ timelineShare: v }))}
      />
      <section id="timeline-panel" data-testid="timeline-panel" className="panel timeline">
        <div className="tl-main">
          <AgentWorkBar />
          <Timeline />
          <UnderTracks />
        </div>
        <EndColumns />
      </section>
    </main>
  )
}

/** The shares of the window's height the timeline may take now: what .grid's rows allow (styles/workspace.css). */
function timelineRange(): { first: number; min: number; max: number } {
  const H = window.innerHeight || 1
  const min = TIMELINE_H.min / H
  return { first: TIMELINE_H.first, min, max: Math.max(min, (H - TITLE_BAR - TIMELINE_H.viewer - 2) / H) }
}
const TITLE_BAR = 38
