import { useEffect, useRef } from 'react'
import rest from './rest.png'
import work from './work-frames.webp'
import done from './done-frames.webp'
import { markPlayer, SHEETS, sheetSize, type Sign } from './player'

/** The mark on a clear ground, filling its box: still, or moving with what the agent does (player.ts). */
export function LiveMark({ sign }: { sign: Sign }) {
  const el = useRef<HTMLSpanElement>(null)
  const player = useRef<ReturnType<typeof markPlayer> | null>(null)
  useEffect(() => {
    const p = markPlayer(el.current!)
    player.current = p
    return () => p.leave()
  }, [])
  useEffect(() => player.current!.show(sign), [sign])
  return (
    <span ref={el} className="live-mark" aria-hidden="true">
      <img src={rest} alt="" draggable={false} />
      <img data-sheet="working" data-src={work} style={sheetSize(SHEETS.working)} alt="" draggable={false} />
      <img data-sheet="done" data-src={done} style={sheetSize(SHEETS.done)} alt="" draggable={false} />
    </span>
  )
}
