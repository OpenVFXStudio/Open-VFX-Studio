// The bar over the timeline: tools, undo and redo, splitting and deleting, the three switches, a marker, what the tool in
// hand does, and the zoom. Every button is a command of the table (commands.ts): its name, its key and when it can run come from
// there.
import { useMemo } from 'react'
import type { Track } from '@ovs/project'
import { useT } from '../i18n'
import { AgentWorkBar } from '../panels/AgentWorkBar'
import { useSource } from '../source/shown'
import { useStudio } from '../store'
import { command, tooltip, type CommandId } from './commands'
import { TimelinePanelButtons } from '../workspace/TimelinePanels'
import { TimelineSwitch } from './TimelineSwitch'
import { fitFramesPerPx, zoomAtPart, zoomPart } from './hitTest'
import type { TimelineView } from './useTimelineView'

/** 24 px line drawings. */
const ICON: Partial<Record<CommandId, string>> = {
  select: 'M6 3l12 9-5.5 1L10 19z',
  blade: 'M6 5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM6 14a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM8 9l12 8M8 15l12-8',
  ripple: 'M9 4H5v16h4M15 4h4v16h-4M12 9v6',
  slip: 'M3 12h18M6 9l-3 3 3 3M18 9l3 3-3 3',
  split: 'M12 3v18M9 7H4v10h5M15 7h5v10h-5',
  undo: 'M9 7L4 12l5 5M4 12h10a6 6 0 0 1 6 6',
  redo: 'M15 7l5 5-5 5M20 12H10a6 6 0 0 0-6 6',
  delete: 'M5 7h14M9 7V4h6v3M7 7l1 13h8l1-13',
  deleteClose: 'M4 5v14M20 5v14M7 12h3M14 12h3M8 9l3 3-3 3M16 9l-3 3 3 3',
  snapping: 'M6 4v8a6 6 0 0 0 12 0V4h-4v8a2 2 0 0 1-4 0V4zM6 8h4M14 8h4',
  linking: 'M10 14a4 4 0 0 0 6 0l3-3a4 4 0 0 0-6-6l-1 1M14 10a4 4 0 0 0-6 0l-3 3a4 4 0 0 0 6 6l1-1',
  closeGaps: 'M4 6h7v12H4zM13 6h7v12h-7z',
  marker: 'M6 3h12v18l-6-5-6 5z',
  fit: 'M4 9V5h4M20 9V5h-4M4 15v4h4M20 15v4h-4M8 12h8',
}

function Tool({ id }: { id: CommandId }) {
  const m = useT()
  const c = command(id)
  const on = useStudio((s) => c.on?.(s))
  // Undo and redo ask which file the viewer shows (act.ts, hasStep).
  useSource((s) => s.asset)
  const off = useStudio((s) => !c.enabled(s) || (c.idle?.(s) ?? false))
  return (
    <button type="button" className="tl-tool" data-command={id} title={tooltip(id, m)} aria-label={c.title(m)} aria-pressed={on} aria-disabled={off || undefined} onClick={() => !off && c.run?.()}>
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d={ICON[id]} />
      </svg>
    </button>
  )
}

const GROUPS: readonly (readonly CommandId[])[] = [['select', 'blade', 'ripple', 'slip'], ['undo', 'redo'], ['split', 'delete', 'deleteClose'], ['snapping', 'linking', 'closeGaps'], ['marker']]

export function Toolbar({ tv, tracks, fps, onDone }: { tv: Pick<TimelineView, 'view' | 'size' | 'zoomTo'>; tracks: readonly Track[]; fps: number; /** The pointer let go of the zoom: the keys are the timeline's again. */ onDone(): void }) {
  const m = useT()
  const tool = useStudio((s) => s.tool)
  const agent = useStudio((s) => s.agentWork.editing.length > 0 || !!s.agentWork.stopped)
  const fitted = useMemo(() => fitFramesPerPx(tracks, fps, tv.size.w), [tracks, fps, tv.size.w])
  const part = zoomPart(tv.view.framesPerPx, fitted)
  return (
    <div className="tl-toolbar" role="toolbar" aria-label={m.timeline.toolbar} data-testid="timeline-toolbar">
      <TimelineSwitch />
      {GROUPS.map((ids) => (
        <div key={ids[0]} className="tl-tools">
          {ids.map((id) => (
            <Tool key={id} id={id} />
          ))}
        </div>
      ))}
      {/* While an agent works it says so in the hint's place: nothing in the bar or under it moves. */}
      <div className="tl-middle">
        {!agent && <span className="tl-hint">{m.timeline.hint[tool]}</span>}
        <AgentWorkBar />
      </div>
      <TimelinePanelButtons />
      <div className="tl-tools">
        <Tool id="fit" />
        <input
          type="range"
          className="tl-zoom"
          min={0}
          max={100}
          step={1}
          value={Math.round(part * 100)}
          aria-label={m.timeline.zoom}
          title={m.timeline.zoom}
          onChange={(e) => tv.zoomTo(zoomAtPart(Number(e.target.value) / 100, fitted))}
          onPointerUp={onDone}
        />
      </div>
    </div>
  )
}
