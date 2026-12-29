// The whole video as a line, under the picture in full screen: there the timeline is not in sight. A press goes to that
// place, a drag looks through the video, and the time under the pointer stands over the line.
import { useRef, useState, type PointerEvent } from 'react'
import type { Marker } from '@ovs/project'
import { useT } from '../i18n'
import { timeCode } from '../timeline/time'
import { useOrbBeside } from '../workspace/orbRoom'

interface Props {
  at: number
  /** How long the video is, in frames. */
  end: number
  fps: number
  range: { in: number; out: number } | null
  markers: readonly Marker[]
  onGo(frame: number): void
  /** It is in the hand (playback waits), or let go. */
  onHold(held: boolean): void
}

export function FullLine({ at, end, fps, range, markers, onGo, onHold }: Props) {
  const m = useT()
  const row = useOrbBeside<HTMLDivElement>(end)
  const line = useRef<HTMLDivElement>(null)
  /** The frame under the pointer. */
  const [over, setOver] = useState<number | null>(null)
  const held = useRef(false)
  if (end <= 0) return null
  const pct = (f: number) => `${(Math.min(end, Math.max(0, f)) / end) * 100}%`
  const frameOf = (e: PointerEvent): number => {
    const r = line.current!.getBoundingClientRect()
    return r.width ? Math.min(end - 1, Math.max(0, Math.floor(((e.clientX - r.left) / r.width) * end))) : 0
  }
  const letGo = () => {
    if (!held.current) return
    held.current = false
    onHold(false)
  }
  return (
    <div ref={row} className="full-row">
      <div
        ref={line}
        className="full-line"
        data-testid="full-line"
        role="slider"
        tabIndex={0}
        aria-label={m.preview.place}
        aria-valuemin={0}
        aria-valuemax={end - 1}
        aria-valuenow={Math.min(at, end - 1)}
        aria-valuetext={timeCode(at, fps)}
        onPointerDown={(e) => {
          if (e.button !== 0) return
          e.currentTarget.setPointerCapture?.(e.pointerId)
          held.current = true
          onHold(true)
          onGo(frameOf(e))
        }}
        onPointerMove={(e) => {
          const f = frameOf(e)
          setOver(f)
          if (held.current && f !== at) onGo(f)
        }}
        onPointerUp={letGo}
        onPointerCancel={letGo}
        onLostPointerCapture={letGo}
        onPointerLeave={() => setOver(null)}
      >
        <i className="full-track">
          {range && <i className="full-range" style={{ left: pct(range.in), right: `calc(100% - ${pct(range.out)})` }} />}
          <i className="full-done" style={{ width: pct(at) }} />
          {markers.map((k) => (
            <i key={k.id} className="full-mark" style={{ left: pct(k.at) }} />
          ))}
        </i>
        <i className="full-knob" style={{ left: pct(at) }} />
        {over !== null && (
          <span className="full-time" aria-hidden="true" style={{ left: `clamp(44px, ${pct(over)}, calc(100% - 44px))` }}>
            {timeCode(over, fps)}
          </span>
        )}
      </div>
    </div>
  )
}
