// The playhead and its time code. They alone follow the playhead, so playing a video neither draws the timeline's
// canvas again nor renders its headers.
import { useStudio } from '../store'
import { RULER_H, xOf, type View } from './hitTest'
import { timeCode } from './time'

/** The red line over the rows, with its head on the ruler. The head is whole at frame 0: it may reach over the headers'
 *  edge. */
export function Playhead({ view, width, dpr }: { view: View; width: number; dpr: number }) {
  const at = useStudio((s) => s.playhead)
  const x = Math.round(xOf(view, at) * dpr) / dpr
  if (x < 0 || x > width) return null
  return (
    <div className="tl-playhead" data-testid="timeline-playhead" aria-hidden="true" style={{ transform: `translateX(${x}px)`, '--tl-line-w': `${Math.max(1, Math.round(dpr * 1.25)) / dpr}px` } as React.CSSProperties}>
      <svg className="tl-playhead-head" viewBox="0 0 13 15" width="13" height="15">
        <path d="M2 0h9a2 2 0 0 1 2 2v6.2a2 2 0 0 1-.7 1.5L6.5 15 .7 9.7A2 2 0 0 1 0 8.2V2a2 2 0 0 1 2-2z" />
      </svg>
    </div>
  )
}

/** Where the playhead is, over the headers. */
export function TimeCode({ fps }: { fps: number }) {
  const at = useStudio((s) => s.playhead)
  return (
    <div className="tl-time" data-testid="timeline-timecode" style={{ height: RULER_H }}>
      {timeCode(at, fps)}
    </div>
  )
}
