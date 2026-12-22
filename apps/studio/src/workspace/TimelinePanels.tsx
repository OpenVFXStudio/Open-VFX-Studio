// The panels of the timeline (registry.ts, TimelinePanel): the one open under the tracks, as tall as the user drags it, and
// the narrow columns at the right end. Each has `data-panel`, as the library and the inspector do: the timeline's keys
// (Delete, S, …) do nothing while the focus is in one (timeline/commands.ts).
import { useRef } from 'react'
import { useT, type Messages } from '../i18n'
import { useStudio } from '../store'
import { COMMANDS, tooltip, type CommandId } from '../timeline/commands'
import { TIMELINE_PANELS } from './panels'
import { shownIn, type TimelinePanel } from './registry'
import { Splitter } from './Splitter'
import { toggleTimelinePanel, UNDER, useWorkspace } from './state'
import { useOrbRoom } from './orbRoom'

export function useTimelinePanels(place: TimelinePanel['place']): TimelinePanel[] {
  const ids = useStudio((s) => shownIn(TIMELINE_PANELS, s).map((p) => p.id).join(' ')).split(' ')
  return TIMELINE_PANELS.filter((p) => p.place === place && ids.includes(p.id))
}

/** A panel's name with its key, when a command of the same name opens it. */
const hint = (p: TimelinePanel, m: Messages): string => (COMMANDS.some((c) => c.id === p.id) ? tooltip(p.id as CommandId, m) : p.name(m))

/** Their buttons, in the timeline's bar. */
export function TimelinePanelButtons() {
  const m = useT()
  const panels = useTimelinePanels('under')
  const under = useWorkspace((s) => s.under)
  if (panels.length === 0) return null
  return (
    <div className="tl-tools tl-panels">
      {panels.map((p) => (
        <button key={p.id} type="button" className="tl-tool" title={hint(p, m)} aria-label={p.name(m)} aria-pressed={under === p.id} onClick={() => toggleTimelinePanel(p.id)}>
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d={p.icon} />
          </svg>
        </button>
      ))}
    </div>
  )
}

/** The panel under the tracks: its height is a share of the timeline's, so both keep their proportions in any window. */
export function UnderTracks() {
  const m = useT()
  const panels = useTimelinePanels('under')
  const under = useWorkspace((s) => s.under)
  const share = useWorkspace((s) => s.underShare)
  const box = useRef<HTMLDivElement>(null)
  const panel = panels.find((p) => p.id === under)
  if (!panel) return null
  const name = panel.name(m)
  return (
    <div ref={box} className="under-tracks" style={{ flexBasis: `${share * 100}%` }}>
      <Splitter
        label={m.workspace.resizeUnder}
        controls="under-tracks"
        testId="under-split"
        panel="below"
        size={share}
        range={UNDER}
        step={0.05}
        perPx={() => 1 / (box.current?.parentElement?.clientHeight || 400)}
        onSize={(v, done) => (done ? useWorkspace.getState().setUnderShare(v) : useWorkspace.setState({ underShare: v }))}
      />
      <section id="under-tracks" data-testid={`timeline-panel-${panel.id}`} data-panel={panel.id} aria-label={name} className="under-body">
        <panel.component />
        {!panel.closes && (
          <button type="button" className="tl-tool under-close" aria-label={m.workspace.closePanel(name)} title={m.workspace.closePanel(name)} onClick={() => useWorkspace.getState().setUnder(null)}>
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M7 7l10 10M17 7L7 17" />
            </svg>
          </button>
        )}
      </section>
    </div>
  )
}

export function EndColumns() {
  const m = useT()
  const panels = useTimelinePanels('end')
  const ref = useOrbRoom<HTMLDivElement>('plain', panels.length)
  if (panels.length === 0) return null
  return (
    <div ref={ref} className="end-columns">
      {panels.map((p) => (
        <section key={p.id} data-testid={`timeline-panel-${p.id}`} data-panel={p.id} aria-label={p.name(m)}>
          <p.component />
        </section>
      ))}
    </div>
  )
}
