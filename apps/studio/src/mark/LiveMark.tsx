import { useEffect, useRef } from 'react'
import rest from './rest.png'
import start from './start-frames.webp'
import work from './work-frames.webp'
import stop from './stop-frames.webp'
import done from './done-frames.webp'
import { markPlayer, PIECES, SHEETS, sheetSize, type Sign } from './player'

const FILES = { start, work, stop, done }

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
      {PIECES.map((p) => (
        <img key={p} data-sheet={p} data-src={FILES[p]} style={sheetSize(SHEETS[p])} alt="" draggable={false} />
      ))}
    </span>
  )
}
