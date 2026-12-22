// Two bars, left and right: how loud a track or the master is while it plays. Moved by meter.ts, not by React.
import { useEffect, useRef } from 'react'
import { addMeter, meterPart, RESTING, unlight, type Meter } from './meter'

export function LevelBars({ track, times, overLabel }: { track: string | null; /** What the peaks are taken times (Meter). */ times?: () => number; overLabel: string }) {
  const el = useRef<HTMLDivElement>(null)
  const k = useRef(times)
  k.current = times
  const meter = useRef<Meter | null>(null)
  useEffect(() => {
    const sides = [...el.current!.querySelectorAll<HTMLElement>('.snd-side')]
    const over = el.current!.querySelector<HTMLElement>('.snd-over')!
    const m: Meter = {
      track,
      times: () => k.current?.() ?? 1,
      sides: [RESTING, RESTING],
      show(now) {
        now.forEach((r, i) => {
          sides[i]!.style.setProperty('--off', String(1 - meterPart(r.db)))
          sides[i]!.style.setProperty('--hold', String(meterPart(r.hold)))
        })
        over.classList.toggle('on', now[0].over || now[1].over)
      },
    }
    meter.current = m
    return addMeter(m)
  }, [track])
  return (
    <div className="snd-bars" ref={el} data-meter={track ?? 'master'}>
      <button type="button" className="snd-over" tabIndex={-1} title={overLabel} aria-label={overLabel} onClick={() => meter.current && unlight(meter.current)} />
      <span className="snd-side" aria-hidden="true" />
      <span className="snd-side" aria-hidden="true" />
    </div>
  )
}
