// Over the picture (outside it): the comment tools on the left, how the picture is looked at on the right.
import { useEffect } from 'react'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { useStudio } from '../store'
import { command, tooltip, type CommandId } from '../timeline/commands'
import { ReviewTools } from './Overlay'
import { fitViewer, setFullScreen, useViewer, ZOOMS } from './viewer'

const ICON: Partial<Record<CommandId, string>> = {
  safeAreas: 'M3 5h18v14H3zM7 8.5h10v7H7z',
  before: 'M12 4v16M4 6h16v12H4z',
  fullScreen: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5',
  inspector: 'M4 5h16v14H4zM14.5 5v14',
}

/** Out of full screen: the corners point inwards. */
export const LEAVE_FULL = 'M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5'

/** A command as a button: its icon (`d`: another one), its name (`label`: another one) while
 *  there is room, its key in the tooltip. */
export function Switch({ id, on, named, d = ICON[id], label }: { id: CommandId; on: boolean; named?: true; d?: string; label?: string }) {
  const m = useT()
  const name = label ?? command(id).title(m)
  return (
    <button type="button" className="icon viewer-switch" aria-label={name} title={label ? tooltip(id, m).replace(command(id).title(m), label) : tooltip(id, m)} aria-pressed={label ? undefined : on} onClick={() => command(id).run?.()}>
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d={d} />
      </svg>
      {named && <span>{name}</span>}
    </button>
  )
}

export function ViewerHead({ tools, inspector, onZoom }: { tools: boolean; inspector: boolean; onZoom(zoom: number): void }) {
  const m = useT()
  const { safe, before, zoom, full } = useViewer()
  const listed = zoom === null || (ZOOMS as readonly number[]).includes(zoom)
  const percent = (z: number) => formats().percent(z * 100)
  return (
    <div className="viewer-head" data-testid="viewer-head">
      {tools && <ReviewTools />}
      <span className="viewer-gap" />
      <Switch id="safeAreas" on={safe} named />
      <Switch id="before" on={before} named />
      <select aria-label={m.viewer.zoom} title={m.viewer.zoomHint} value={zoom === null ? 'fit' : String(zoom)} onChange={(e) => (e.target.value === 'fit' ? fitViewer() : onZoom(Number(e.target.value)))}>
        <option value="fit">{m.viewer.fit}</option>
        {!listed && <option value={String(zoom)}>{percent(zoom!)}</option>}
        {ZOOMS.map((z) => (
          <option key={z} value={String(z)}>
            {percent(z)}
          </option>
        ))}
      </select>
      <Switch id="fullScreen" on={full} />
      <Switch id="inspector" on={inspector} />
    </div>
  )
}

/** The frame's title-safe (90 %) and action-safe (95 %) areas, and its middle. */
export function SafeAreas() {
  return (
    <div className="safe-areas" data-testid="safe-areas" aria-hidden="true">
      <i style={{ inset: '2.5%' }} />
      <i style={{ inset: '5%' }} />
      <b />
    </div>
  )
}

/** "Without effects and colour", over the picture while it shows that, so it is never taken for the video. */
export function BeforeBadge() {
  const m = useT()
  const before = useViewer((v) => v.before)
  return before ? <span className="viewer-before">{m.viewer.before}</span> : null
}

/** Escape, and the screen's own way out of full screen, end it. */
export function useFullScreenEnds(): void {
  const full = useViewer((v) => v.full)
  const project = useStudio((s) => s.project !== null)
  useEffect(() => {
    if (!full) return
    if (!project) return setFullScreen(false)
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || document.querySelector('[aria-modal="true"], [role="menu"], .agent-window')) return
      e.preventDefault()
      e.stopPropagation()
      setFullScreen(false)
    }
    // Only once the screen was really taken does leaving it end this too.
    const onChange = () => {
      if (!document.fullscreenElement) useViewer.setState({ full: false })
    }
    window.addEventListener('keydown', onKey, true)
    document.addEventListener('fullscreenchange', onChange)
    return () => {
      window.removeEventListener('keydown', onKey, true)
      document.removeEventListener('fullscreenchange', onChange)
    }
  }, [full, project])
}
